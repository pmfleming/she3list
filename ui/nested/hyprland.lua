hl.monitor({ output = "", mode = "1280x720@60", position = "auto", scale = 1 })
hl.config({
  misc = { disable_hyprland_logo = true, disable_splash_rendering = true },
  ecosystem = { no_update_news = true, no_donation_nag = true },
  animations = { enabled = false },
})
hl.bind("SUPER + F8", hl.dsp.global("she3list:battery"))
hl.bind("SUPER + F9", hl.dsp.global("she3list-stand:panel"))
hl.bind("SUPER + F10", hl.dsp.global("she3list:panel"))
hl.bind("SUPER + F11", hl.dsp.global("she3list:media"))
hl.bind("SUPER + F12", hl.dsp.global("she3list:time-weather"))
hl.bind("SUPER + O", hl.dsp.global("she3list:audio"))
