// Gives a file its own icon in Finder: swift finder-icon.swift <icon.icns> <file>
// The icon lives in an extended attribute, so it stays on this Mac and does not travel with a download.
import AppKit

let args = CommandLine.arguments
guard args.count == 3, let icon = NSImage(contentsOfFile: args[1]),
      NSWorkspace.shared.setIcon(icon, forFile: args[2], options: []) else { exit(1) }
