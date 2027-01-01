local M = {}

local function notify_failure(message)
	ya.notify({
		title = "Clipboard",
		content = message,
		level = "error",
		timeout = 5,
	})
end

local function publish(paths, cut)
	ya.async(function()
		local command = Command("@out@/bin/clip-daemon"):arg("publish-files")
		if cut then
			command = command:arg("--cut")
		end
		-- What comes after this is a path, whatever it begins with.
		command = command:arg("--")
		for _, path in ipairs(paths) do
			command = command:arg(path)
		end

		-- The command gives up by itself when the daemon does not answer.
		local output, start_error = command:output()
		if not output then
			return notify_failure("Could not start clip-daemon: " .. tostring(start_error))
		end
		if not output.status.success then
			local reason = output.stderr:match("^Error: ([^\n]+)") or "unknown error"
			return notify_failure("Could not publish copied files: " .. reason)
		end
	end)
end

function M:setup()
	ps.sub("@yank", function()
		local paths = {}
		for _, url in pairs(cx.yanked) do
			paths[#paths + 1] = tostring(url)
		end
		if #paths > 0 then
			publish(paths, cx.yanked.is_cut)
		end
	end)
end

return M
