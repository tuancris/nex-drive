# Settings for dmgbuild. Finder window coordinates are in points, from the top-left corner.
# The arrow is a file with its own icon (dmg-arrow.swift). Its name is one no-break space, so no label shows;
# dmgbuild trims -D values, so only its folder is passed.
files = [defines["app"], defines["arrow_dir"] + "/\u00a0"]
symlinks = {"Applications": "/Applications"}
icon_locations = {"NexDrive.app": (250, 180), "\u00a0": (460, 180), "Applications": (670, 180)}
# The mounted disk shows the app's icon instead of the plain drive.
icon = defines["icon"]
# The size, with the title bar, that Finder gives a new window. Some versions ignore the one stored here and use that
# anyway, so any other size would leave the icons off centre.
window_rect = ((180, 200), (920, 436))
icon_size = 128
text_size = 14
show_status_bar = False
show_tab_view = False
show_toolbar = False
show_pathbar = False
show_sidebar = False
default_view = "icon-view"
format = "ULMO"
