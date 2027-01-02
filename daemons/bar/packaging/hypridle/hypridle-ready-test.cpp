// What hypridle tells systemd, with a made-up socket and a made-up time. The build of the
// package runs it, see default.nix.
#undef NDEBUG
#include <cassert>
#include "ShelllistReady.hpp"

static int listen(const std::string& path) {
    sockaddr_un address{};
    address.sun_family = AF_UNIX;
    std::memcpy(address.sun_path, path.c_str(), path.size());
    socklen_t length = offsetof(sockaddr_un, sun_path) + path.size();
    if (path[0] == '@')
        address.sun_path[0] = '\0';
    else
        ++length;
    const int fd = socket(AF_UNIX, SOCK_DGRAM | SOCK_NONBLOCK, 0);
    assert(bind(fd, reinterpret_cast<sockaddr*>(&address), length) == 0);
    return fd;
}

static std::string heard(int fd) {
    char message[256];
    const auto length = recv(fd, message, sizeof(message), 0);
    return length < 0 ? "nothing" : std::string(message, length);
}

static bool ready(const char* address) {
    setenv("NOTIFY_SOCKET", address, 1);
    shelllistTakeNotifySocket();
    // From here on, and not only when it is ready.
    assert(!getenv("NOTIFY_SOCKET"));
    assert(system("test -z \"${NOTIFY_SOCKET+set}\"") == 0);
    g_shelllistReady.reset();
    assert(shelllistNotifyWell() == 0);
    return shelllistNotifyReady();
}

int main() {
    using namespace std::chrono_literals;
    const int socket = listen("notify");

    // No address, and those that are none. Somebody listens at the relative one.
    assert(ready(""));
    for (const char* bad : {"notify", "./notify", "@", "vsock:2:1"})
        assert(!ready(bad));
    assert(shelllistNotifyWell(std::chrono::steady_clock::now() + 1h) == 0);
    assert(heard(socket) == "nothing");

    const std::string name = "@hypridle-ready-test-" + std::to_string(getpid());
    const int abstract = listen(name);
    assert(ready(name.c_str()));
    assert(heard(abstract).starts_with("READY=1\n"));
    const auto begun = *g_shelllistReady;
    assert(shelllistNotifyWell(begun + 59s) == 0 && heard(abstract) == "nothing");

    // While the queue is full it goes on, and tells it later.
    int full = 0;
    while (shelllistTell(name, "full", MSG_DONTWAIT) == 0)
        ++full;
    assert(shelllistNotifyWell(begun + 60s) == 0);
    for (; full; --full)
        assert(heard(abstract) == "full");
    assert(heard(abstract) == "nothing");
    assert(shelllistNotifyWell(begun + 65s) == 0 && heard(abstract) == "RESTART_RESET=1");
    assert(shelllistNotifyWell(begun + 70s) == 0 && heard(abstract) == "nothing");

    // A systemd that is gone is an error once, and then it is left alone.
    assert(ready(name.c_str()));
    close(abstract);
    assert(shelllistNotifyWell(*g_shelllistReady + 60s) == ECONNREFUSED);
    assert(shelllistNotifyWell(*g_shelllistReady + 65s) == 0);
}
