#pragma once
// Small native readiness hook for managed hypridle, until upstream provides
// sd_notify readiness. No log scraping, shell helpers, or new link dependency.
#include <cerrno>
#include <chrono>
#include <cstdlib>
#include <cstring>
#include <cstddef>
#include <optional>
#include <string>
#include <string_view>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

inline bool shelllistManagedConfig() {
    const char* value = std::getenv("BAR_DAEMON_IDLE_MANAGED");
    return value && std::strcmp(value, "1") == 0;
}

// The notify socket of this process, from its start until it has said that it runs well.
// Empty after that, and when it was given none.
inline std::string g_shelllistNotify;
// Since when it is ready.
inline std::optional<std::chrono::steady_clock::time_point> g_shelllistReady;

// The first thing that hypridle does, before it listens for anything that starts a program:
// what it starts must not speak to systemd in its name.
inline void shelllistTakeNotifySocket() {
    const char* given = std::getenv("NOTIFY_SOCKET");
    g_shelllistNotify = given ? given : "";
    unsetenv("NOTIFY_SOCKET");
}

// Only an absolute path and an abstract name are an address. 0, or the error.
inline int shelllistTell(const std::string& path, std::string_view message, int flags) {
    sockaddr_un address{};
    address.sun_family = AF_UNIX;
    const bool abstract = path.starts_with('@') && path.size() > 1;
    if (path.size() >= sizeof(address.sun_path) || (!abstract && !path.starts_with('/')))
        return EINVAL;
    std::memcpy(address.sun_path, path.c_str(), path.size() + 1);
    if (abstract)
        address.sun_path[0] = '\0';
    const int fd = socket(AF_UNIX, SOCK_DGRAM | SOCK_CLOEXEC, 0);
    if (fd < 0)
        return errno;
    const auto sent = sendto(fd, message.data(), message.size(), MSG_NOSIGNAL | flags,
        reinterpret_cast<const sockaddr*>(&address),
        offsetof(sockaddr_un, sun_path) + path.size() + (abstract ? 0 : 1));
    const int error = sent < 0 ? errno : 0;
    close(fd);
    return error;
}

inline bool shelllistNotifyReady() {
    if (g_shelllistNotify.empty())
        return true; // Running manually, outside a notify-type unit.
    if (shelllistTell(g_shelllistNotify, "READY=1\nSTATUS=Idle listeners and session integration initialized", 0))
        return false;
    g_shelllistReady = std::chrono::steady_clock::now();
    return true;
}

// Once hypridle has been ready for a minute, tells systemd one time that its next failure
// counts as the first. Called again and again by the thread that polls, which it never
// holds up: while the queue of systemd is full, the next call tries again. The error, if it
// could not be told.
inline int shelllistNotifyWell(std::chrono::steady_clock::time_point now = std::chrono::steady_clock::now()) {
    if (g_shelllistNotify.empty() || !g_shelllistReady || now - *g_shelllistReady < std::chrono::seconds(60))
        return 0;
    const int error = shelllistTell(g_shelllistNotify, "RESTART_RESET=1", MSG_DONTWAIT);
    if (error == EAGAIN)
        return 0;
    g_shelllistNotify.clear();
    return error;
}
