-- Exercise the installed plugin without publishing to the real clipboard.
local plugin_path, daemon_path = assert(arg[1]), assert(arg[2])
local callback, arguments, notified, scenario
local command = {}
function command:arg(value)
	assert(type(value) == "string")
	arguments[#arguments + 1] = value
	return self
end
function command:output()
	if scenario == "start" then return nil, "start failed" end
	if scenario == "refused" then
		return { status = { success = false }, stderr = "Error: nothing was done: made up\n\nCaused by:\n    more\n" }
	end
	if scenario == "killed" then return { status = { success = false }, stderr = "" } end
	return { status = { success = true }, stderr = "" }
end
Command = setmetatable({}, {
	__call = function(_, path)
		assert(path == daemon_path, "plugin must use its packaged daemon")
		arguments = {}
		return command
	end,
})
ya = {
	async = function(fn) fn() end,
	notify = function(value)
		assert(value.level == "error" and value.title == "Clipboard")
		assert(type(value.content) == "string" and #value.content > 0)
		notified = value.content
	end,
}
ps = { sub = function(event, fn) assert(event == "@yank"); callback = fn end }
assert(loadfile(plugin_path))():setup()
assert(type(callback) == "function")
local function run(mode, cut, paths)
	scenario = mode
	arguments, notified = nil, nil
	cx = { yanked = setmetatable({ is_cut = cut }, {
		__pairs = function() return ipairs(paths) end,
	}) }
	callback()
end
for _, cut in ipairs({ false, true }) do
	local paths = { "/tmp/file with spaces", "/tmp/quote'and\nnewline", "--cut" }
	run("ok", cut, paths)
	local expected = cut and { "publish-files", "--cut", "--" } or { "publish-files", "--" }
	for _, path in ipairs(paths) do expected[#expected + 1] = path end
	assert(#arguments == #expected)
	for index, value in ipairs(expected) do assert(arguments[index] == value) end
	assert(not notified)
end
run("ok", false, {})
assert(not arguments and not notified)
for failure, message in pairs({
	start = "Could not start clip-daemon: start failed",
	refused = "Could not publish copied files: nothing was done: made up",
	killed = "Could not publish copied files: unknown error",
}) do
	run(failure, false, { "/tmp/file" })
	assert(notified == message, "wrong notification: " .. tostring(notified))
end
print("Yazi clipboard plugin: copy/cut, literal paths, empty selection and failures passed")
