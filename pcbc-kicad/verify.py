# SPDX-License-Identifier: GPL-3.0-or-later
"""The Check action's entrypoint (KiCad runs it with the plugin folder as its directory). Its identifier and file keep
the name `verify` from P1, so a toolbar or hotkey the owner set for it holds."""
import entry

entry.main("check")
