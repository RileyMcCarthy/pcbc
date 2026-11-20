# SPDX-License-Identifier: GPL-3.0-or-later
"""The findings window and Sync's approval (wxPython, in the action's own process: KiCad's wx is another process's,
§34.3.1). It decides nothing: rows, notes and messages come from `flows` and `shim`, and a jump is one API call.
P2's physics window (§34.3) replaces this window and keeps its rows."""
import wx

import actions
import shim
from kiapi.client import Refused

COLUMNS = [("who", 60), ("severity", 70), ("code", 190), ("text", 520), ("measure", 200), ("source", 360)]


def message(text):
    wx.MessageBox(text, "pcbc", wx.OK | wx.ICON_INFORMATION)


def locate_pcbc(why):
    """Locate pcbc: the owner picks the binary; its path, or None."""
    with wx.FileDialog(None, f"Locate pcbc ({why})", style=wx.FD_OPEN | wx.FD_FILE_MUST_EXIST) as d:
        return d.GetPath() if d.ShowModal() == wx.ID_OK else None


def approve(lines):
    """Sync's list of live changes, shown before anything is pushed; Apply or Cancel."""
    with wx.Dialog(None, title="pcbc: Sync rules", style=wx.DEFAULT_DIALOG_STYLE | wx.RESIZE_BORDER) as d:
        sizer = wx.BoxSizer(wx.VERTICAL)
        sizer.Add(wx.StaticText(d, label="Sync rules will make these changes in KiCad's open project:"), 0, wx.ALL, 8)
        text = wx.TextCtrl(d, value="\n".join(lines), style=wx.TE_MULTILINE | wx.TE_READONLY, size=(720, 360))
        sizer.Add(text, 1, wx.EXPAND | wx.LEFT | wx.RIGHT, 8)
        buttons = wx.StdDialogButtonSizer()
        ok = wx.Button(d, wx.ID_OK, "Apply")
        buttons.AddButton(ok)
        buttons.AddButton(wx.Button(d, wx.ID_CANCEL))
        buttons.Realize()
        sizer.Add(buttons, 0, wx.ALL | wx.ALIGN_RIGHT, 8)
        d.SetSizerAndFit(sizer)
        return d.ShowModal() == wx.ID_OK


class Findings(wx.Frame):
    def __init__(self, client, result):
        super().__init__(None, title=f"pcbc: {result.action} — {result.project}", size=(1400, 600))
        self.client = client
        self.result = result
        panel = wx.Panel(self)
        sizer = wx.BoxSizer(wx.VERTICAL)
        head = [result.summary] + result.notes
        if result.action == "Verify physics":
            head.append("Verdicts: live board, saved sheet and project. Verify physics re-runs KiCad's DRC.")
        sizer.Add(wx.StaticText(panel, label="\n".join(h for h in head if h)), 0, wx.ALL, 8)
        self.list = wx.ListCtrl(panel, style=wx.LC_REPORT | wx.LC_SINGLE_SEL)
        for i, (name, width) in enumerate(COLUMNS):
            self.list.InsertColumn(i, name, width=width)
        for row in result.rows:
            at = self.list.GetItemCount()
            self.list.InsertItem(at, row["who"])
            for i, (name, _) in enumerate(COLUMNS[1:], start=1):
                self.list.SetItem(at, i, str(row.get(name) or ""))
        sizer.Add(self.list, 1, wx.EXPAND | wx.LEFT | wx.RIGHT, 8)
        jump = wx.Button(panel, label="Jump")
        sizer.Add(jump, 0, wx.ALL, 8)
        panel.SetSizer(sizer)
        self.status = self.CreateStatusBar()
        self.status.SetStatusText(" ".join(f"{k} {v} ms" for k, v in result.timing_ms.items()))
        jump.Bind(wx.EVT_BUTTON, self.on_jump)
        self.list.Bind(wx.EVT_LIST_ITEM_ACTIVATED, self.on_jump)

    def on_jump(self, _event):
        at = self.list.GetFirstSelected()
        if at < 0:
            return
        row = self.result.rows[at]
        if not row["jump"]:
            self.status.SetStatusText("this finding has no place on the board")
            return
        try:
            actions.focus(self.client, self.result.board, row["jump"])
            self.status.SetStatusText(f"focused {len(row['jump'])} item(s)")
        except Refused as e:
            self.status.SetStatusText(shim.refusal("FocusOnItems", e.status, e.message))


class Window:
    """What `entry.run` asks of the window: the wx application, made once, and its dialogs."""

    def __init__(self):
        self.application = wx.App(False)

    approve = staticmethod(approve)
    locate_pcbc = staticmethod(locate_pcbc)
    message = staticmethod(message)

    def show(self, client, result):
        frame = Findings(client, result)
        frame.Show()
        frame.Raise()
        self.application.MainLoop()
