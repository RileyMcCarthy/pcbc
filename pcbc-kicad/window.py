# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window (docs/rust-architecture.md §34.3): wxPython in the action's own process (KiCad's wx is another
process's, §34.3.1). It draws a `session.Session` and decides nothing: its rows, banners and scope come from `pcbc
spec show` through `shim`, every edit is a pcbc verb (the rules write after each), and every stop is shown in it and
named on its status line, never left as a traceback alone."""
import ctypes
import ctypes.util
import sys
import traceback

import wx

import session as sessions
import shim
from kiapi.client import Refused, Unanswered

STOPS = (shim.Stop, Refused, Unanswered)
FINDING_COLUMNS = [("who", 60), ("severity", 70), ("code", 190), ("text", 520), ("measure", 200), ("source", 360)]
PHYSICS_COLUMNS = [("statement", 280), ("field", 230), ("source", 480), ("where", 170), ("verdict", 300)]
GREY = wx.Colour(130, 130, 130)
RED = wx.Colour(190, 30, 30)
AMBER = wx.Colour(160, 100, 0)
PHYSICS_TAB, FINDINGS_TAB = 0, 1
SIZE = (1500, 760)
NOTES_LINES = 4
BANNER_BUTTONS = {"sync": "Sync rules", "accept": "Accept", "init": "Create physics file", "verify": "Verify physics", "locate": "Locate pcbc", "errors": "Show all errors"}


def fit(size, area):
    """Where a frame of `size` goes in a display's work area `area` (x, y, width, height): no larger than the area,
    centred in it. Returns (position, size)."""
    x, y, width, height = area
    w, h = min(size[0], width), min(size[1], height)
    return (x + (width - w) // 2, y + (height - h) // 2), (w, h)


def pointer_area():
    """The work area of the display the pointer is on, where the owner just pressed the button in KiCad (the first
    display when the pointer is on none)."""
    return wx.Display(max(wx.Display.GetFromPoint(wx.GetMousePosition()), 0)).GetClientArea().Get()


def modal(dialog):
    """A dialog shown modal over the window that opened it: macOS puts a dialog with no position, and a native alert,
    where it chooses, which can be another display."""
    dialog.CentreOnParent()
    return dialog.ShowModal()


def ask(parent, text, title, style):
    """A question or a warning over the window, in wx's own message dialog (the native alert cannot be placed): the
    button pressed, wx.ID_YES, wx.ID_NO or wx.ID_OK."""
    with wx.GenericMessageDialog(parent, text, title, style) as d:
        return modal(d)


def bring_to_front(frame):
    """The window raised and its application made active: wx raises a frame within its application only, so on macOS
    the application asks AppKit to activate it (`NSApp activateIgnoringOtherApps:`)."""
    frame.Show()
    frame.Iconize(False)
    frame.Raise()
    if sys.platform == "darwin":
        objc = ctypes.cdll.LoadLibrary(ctypes.util.find_library("objc"))
        objc.objc_getClass.restype = ctypes.c_void_p
        objc.sel_registerName.restype = ctypes.c_void_p
        send = objc.objc_msgSend
        send.restype = ctypes.c_void_p
        send.argtypes = [ctypes.c_void_p, ctypes.c_void_p]
        app = send(objc.objc_getClass(b"NSApplication"), objc.sel_registerName(b"sharedApplication"))
        activate = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_bool)(ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value)
        activate(app, objc.sel_registerName(b"activateIgnoringOtherApps:"), True)


def listing(parent, title, intro, lines, accept=None):
    """Lines too many for a message, read-only under `intro`, over the window: with `accept`, that button and Cancel
    (True when accepted); without, Close."""
    with wx.Dialog(parent, title=title, style=wx.DEFAULT_DIALOG_STYLE | wx.RESIZE_BORDER) as d:
        sizer = wx.BoxSizer(wx.VERTICAL)
        sizer.Add(wx.StaticText(d, label=intro), 0, wx.ALL, 8)
        sizer.Add(wx.TextCtrl(d, value="\n".join(lines), style=wx.TE_MULTILINE | wx.TE_READONLY, size=(720, 360)), 1, wx.EXPAND | wx.LEFT | wx.RIGHT, 8)
        buttons = wx.StdDialogButtonSizer()
        if accept:
            buttons.AddButton(wx.Button(d, wx.ID_OK, accept))
        buttons.AddButton(wx.Button(d, wx.ID_CANCEL, "Cancel" if accept else "Close"))
        buttons.Realize()
        sizer.Add(buttons, 0, wx.ALL | wx.ALIGN_RIGHT, 8)
        d.SetSizerAndFit(sizer)
        return modal(d) == wx.ID_OK


def approve(parent, lines):
    """Sync's list of live changes, shown before anything is pushed; Apply or Cancel (§34.5 step 2)."""
    return listing(parent, "pcbc: Sync rules", "Sync rules will make these changes in KiCad's open project:", lines, accept="Apply")


class SetDialog(wx.Dialog):
    """One field's new value: Starlark text, GAP where GAP may stand, or removed; and its citation, which the window
    requires for a number (§34.3.4, question 6)."""

    def __init__(self, parent, row, field):
        super().__init__(parent, title=f"pcbc: set {field['name']} of {row['id']}", style=wx.DEFAULT_DIALOG_STYLE | wx.RESIZE_BORDER)
        self.answer = None
        sizer = wx.BoxSizer(wx.VERTICAL)
        about = f"{field['name']}: {field['type']}. {field['doc']}\nNow: {field['value'] or '(absent)'}"
        if field["source"]:
            about += f"\nSource now: {field['source']}"
        sizer.Add(wx.StaticText(self, label=about), 0, wx.ALL, 8)
        grid = wx.FlexGridSizer(2, 2, 6, 6)
        grid.AddGrowableCol(1)
        grid.Add(wx.StaticText(self, label="Value"), 0, wx.ALIGN_CENTER_VERTICAL)
        self.value = wx.TextCtrl(self, value=field["value"] if field["state"] == "set" else "", size=(520, -1))
        grid.Add(self.value, 1, wx.EXPAND)
        need = "required: the value holds a number" if field["cite"] else "where the value comes from"
        grid.Add(wx.StaticText(self, label=f"Source ({need})"), 0, wx.ALIGN_CENTER_VERTICAL)
        self.cite = wx.TextCtrl(self, size=(520, -1))
        grid.Add(self.cite, 1, wx.EXPAND)
        sizer.Add(grid, 0, wx.EXPAND | wx.ALL, 8)
        buttons = wx.BoxSizer(wx.HORIZONTAL)
        for label, what, shown in (("Set", "value", True), ("GAP", "GAP", field["gap"]), ("Remove field", "-", field["state"] != "absent"), ("Cancel", None, True)):
            if shown:
                b = wx.Button(self, label=label)
                b.Bind(wx.EVT_BUTTON, lambda _e, w=what: self.done(w))
                buttons.Add(b, 0, wx.LEFT, 6)
        sizer.Add(buttons, 0, wx.ALL | wx.ALIGN_RIGHT, 8)
        self.SetSizerAndFit(sizer)

    def done(self, what):
        if what == "value":
            self.answer = (self.value.GetValue(), self.cite.GetValue())
        elif what is not None:
            self.answer = (what, "")
        self.EndModal(wx.ID_OK if self.answer else wx.ID_CANCEL)


class AddDialog(wx.Dialog):
    """A statement to add: its kind (what the scope offers first, §34.3.2), its nets, pads or part in order (a Path's
    stations with Up and Down), its fields and its source."""

    def __init__(self, parent, offers, kinds):
        super().__init__(parent, title="pcbc: add a statement", style=wx.DEFAULT_DIALOG_STYLE | wx.RESIZE_BORDER)
        self.kinds = kinds
        self.offers = offers + [(k, []) for k in sorted(kinds) if k not in {o[0] for o in offers}]
        self.answer = None
        sizer = wx.BoxSizer(wx.VERTICAL)
        labels = [f"{k}({', '.join(p)})" if p else k for k, p in self.offers]
        self.choice = wx.Choice(self, choices=labels)
        self.choice.Bind(wx.EVT_CHOICE, lambda _e: self.pick(self.choice.GetSelection()))
        sizer.Add(self.choice, 0, wx.EXPAND | wx.ALL, 8)
        self.doc = wx.StaticText(self, label="")
        sizer.Add(self.doc, 0, wx.LEFT | wx.RIGHT, 8)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.positionals = wx.ListBox(self, size=(360, 140))
        row.Add(self.positionals, 1, wx.EXPAND)
        side = wx.BoxSizer(wx.VERTICAL)
        for label, step in (("Up", -1), ("Down", 1)):
            b = wx.Button(self, label=label)
            b.Bind(wx.EVT_BUTTON, lambda _e, s=step: self.move(s))
            side.Add(b, 0, wx.BOTTOM, 4)
        self.extra = wx.TextCtrl(self, style=wx.TE_PROCESS_ENTER)
        self.extra.SetHint("net, REF:NUMBER or part, Enter")
        self.extra.SetMinSize(self.extra.GetSizeFromTextSize(self.extra.GetTextExtent(self.extra.GetHint()).x))  # its hint whole
        self.extra.Bind(wx.EVT_TEXT_ENTER, self.append)
        side.Add(self.extra, 0, wx.EXPAND)
        row.Add(side, 0, wx.LEFT, 6)
        sizer.Add(row, 1, wx.EXPAND | wx.ALL, 8)
        self.fields = wx.TextCtrl(self, style=wx.TE_MULTILINE, size=(-1, 120))
        self.fields.SetHint("one field per line: name = value")
        sizer.Add(self.fields, 0, wx.EXPAND | wx.LEFT | wx.RIGHT, 8)
        self.source = wx.TextCtrl(self)
        self.source.SetHint("source: where its numbers come from (required)")
        sizer.Add(self.source, 0, wx.EXPAND | wx.ALL, 8)
        buttons = wx.StdDialogButtonSizer()
        ok = wx.Button(self, wx.ID_OK, "Add")
        ok.Bind(wx.EVT_BUTTON, self.done)
        buttons.AddButton(ok)
        buttons.AddButton(wx.Button(self, wx.ID_CANCEL))
        buttons.Realize()
        sizer.Add(buttons, 0, wx.ALL | wx.ALIGN_RIGHT, 8)
        self.SetSizerAndFit(sizer)
        self.doc_width = self.GetClientSize().width - 16
        self.choice.SetSelection(0)
        self.pick(0)

    def pick(self, at):
        """A kind picked: its description wrapped to the dialog's width, the dialog as tall as it then needs."""
        kind, positionals = self.offers[at]
        d = self.kinds[kind]
        names = [p["name"] for p in d["positional"]] + ([f"{d['variadic']['name']}…"] if d.get("variadic") else [])
        self.doc.SetLabel(f"{d['doc']}\nIn order: {', '.join(names) or 'none'}. Fields: {', '.join(f['name'] for f in d['named'] if f['name'] != 'source')}.")
        self.doc.Wrap(self.doc_width)
        self.positionals.Set(positionals)
        self.Fit()

    def move(self, step):
        at = self.positionals.GetSelection()
        items = list(self.positionals.GetItems())
        to = at + step
        if at < 0 or not 0 <= to < len(items):
            return
        items[at], items[to] = items[to], items[at]
        self.positionals.Set(items)
        self.positionals.SetSelection(to)

    def append(self, _event):
        if self.extra.GetValue().strip():
            self.positionals.Append(self.extra.GetValue().strip())
            self.extra.SetValue("")

    def done(self, _event):
        fields = []
        for line in self.fields.GetValue().splitlines():
            if line.strip():
                k, _, v = line.partition("=")
                fields.append((k.strip(), v.strip()))
        self.answer = (self.offers[self.choice.GetSelection()][0], list(self.positionals.GetItems()), fields, self.source.GetValue())
        self.EndModal(wx.ID_OK)


class PhysicsWindow(wx.Frame):
    """The project's physics window: its scope, banners, the physics rows and the findings of the last check."""

    def __init__(self, s, lock=None):
        pos, size = fit(SIZE, pointer_area())
        super().__init__(None, title=f"pcbc physics — {s.project}", pos=pos, size=size)
        self.s = s
        self.lock = lock
        self.ended = False
        self.failing = {}
        self.entries = []
        self.order = []
        panel = wx.Panel(self)
        self.panel = panel
        sizer = wx.BoxSizer(wx.VERTICAL)
        self.scope_text = wx.StaticText(panel, label="")
        sizer.Add(self.scope_text, 0, wx.ALL, 6)
        self.banner_box = wx.BoxSizer(wx.VERTICAL)
        sizer.Add(self.banner_box, 0, wx.LEFT | wx.RIGHT, 6)
        bar = wx.BoxSizer(wx.HORIZONTAL)
        self.buttons = {}
        for key, label in (("verify", "Verify physics"), ("full", "Full check"), ("sync", "Sync rules"), ("set", "Set…"), ("add", "Add…"), ("remove", "Remove"), ("jump", "Jump"), ("whole", "Whole file"), ("locate", "Locate pcbc")):
            b = wx.Button(panel, label=label)
            b.Bind(wx.EVT_BUTTON, lambda _e, k=key: self.guarded(getattr(self, f"on_{k}")))
            bar.Add(b, 0, wx.RIGHT, 4)
            self.buttons[key] = b
        self.pick_toggle = wx.ToggleButton(panel, label="Pick in order")
        self.pick_toggle.Bind(wx.EVT_TOGGLEBUTTON, lambda _e: self.guarded(self.on_pick))
        bar.Add(self.pick_toggle, 0, wx.RIGHT, 4)
        sizer.Add(bar, 0, wx.ALL, 6)
        self.book = wx.Notebook(panel)
        self.physics = wx.ListCtrl(self.book, style=wx.LC_REPORT | wx.LC_SINGLE_SEL)
        for i, (name, width) in enumerate(PHYSICS_COLUMNS):
            self.physics.InsertColumn(i, name, width=width)
        self.physics.Bind(wx.EVT_LIST_ITEM_ACTIVATED, lambda _e: self.guarded(self.on_set))
        self.findings = wx.ListCtrl(self.book, style=wx.LC_REPORT | wx.LC_SINGLE_SEL)
        for i, (name, width) in enumerate(FINDING_COLUMNS):
            self.findings.InsertColumn(i, name, width=width)
        self.findings.Bind(wx.EVT_LIST_ITEM_ACTIVATED, lambda _e: self.guarded(self.on_jump))
        self.book.AddPage(self.physics, "Physics")
        self.book.AddPage(self.findings, "Findings")
        sizer.Add(self.book, 1, wx.EXPAND | wx.LEFT | wx.RIGHT, 6)
        # The notes: wrapped to the window's width, NOTES_LINES tall and scrolled past that, so a long note neither runs
        # under the status bar nor takes the rows' height.
        self.notes = wx.TextCtrl(panel, style=wx.TE_MULTILINE | wx.TE_READONLY | wx.BORDER_NONE)
        self.notes.SetMinSize((-1, self.notes.GetCharHeight() * NOTES_LINES + 4))
        self.notes.SetBackgroundColour(panel.GetBackgroundColour())
        sizer.Add(self.notes, 0, wx.EXPAND | wx.ALL, 6)
        panel.SetSizer(sizer)
        self.status = self.CreateStatusBar()
        self.timer = wx.Timer(self)
        self.Bind(wx.EVT_TIMER, lambda _e: self.guarded(self.on_poll, "poll"), self.timer)
        self.pick_timer = wx.Timer(self)
        self.Bind(wx.EVT_TIMER, lambda _e: self.guarded(self.on_pick_poll, "pick"), self.pick_timer)
        self.Bind(wx.EVT_CLOSE, self.on_close)

    # Every handler runs guarded: a stop is said in the window and on its status line.

    def say(self, text):
        self.status.SetStatusText(text)
        print(text, flush=True)

    def guarded(self, handler, tick=None):
        """A handler run: a stop is said, the plugin's own failure is said with its traceback in the log. A timer's
        handler names its timer (`tick`): its failure is said when it begins or changes, not again at each tick while
        it holds, and its end is said once."""
        try:
            handler()
        except STOPS as e:
            said, trace = str(e), None
        except Exception as e:  # noqa: BLE001 - the plugin's own failure, reported, never swallowed
            said, trace = f"the plugin failed: {type(e).__name__}: {e}", traceback.format_exc()
        else:
            if tick in self.failing:
                self.say(f"no longer: {self.failing.pop(tick)}")
            return
        if tick is not None:
            if self.failing.get(tick) == said:
                return
            self.failing[tick] = said
        if trace:
            print(trace, end="", file=sys.stderr, flush=True)
        self.say(said)
        self.notes.ChangeValue(said + (" (traceback in the log)" if trace else ""))

    # Drawing.

    def draw(self):
        s = self.s
        self.scope_text.SetLabel(shim.scope_line(s.scope) + ("" if not s.scope["notes"] else "  (" + "; ".join(s.scope["notes"]) + ")"))
        self.banner_box.Clear(True)
        for text, button in s.banners():
            line = wx.BoxSizer(wx.HORIZONTAL)
            line.Add(wx.StaticText(self.panel, label=text), 0, wx.ALIGN_CENTER_VERTICAL | wx.RIGHT, 8)
            if button:
                b = wx.Button(self.panel, label=BANNER_BUTTONS[button])
                b.Bind(wx.EVT_BUTTON, lambda _e, k=button: self.guarded(getattr(self, f"on_{k}")))
                line.Add(b, 0)
            self.banner_box.Add(line, 0, wx.BOTTOM, 2)
        self.physics.DeleteAllItems()
        self.entries = []
        for r in s.rows():
            at = self.physics.GetItemCount()
            lock = "" if r["editable"] else f"  [read-only: {r['read_only']}]"
            self.physics.InsertItem(at, ", ".join(r["ids"]) + lock)
            self.physics.SetItem(at, 3, r["at"])
            self.physics.SetItem(at, 4, r["verdict"])
            if r["verdict_state"] == "stale":
                self.physics.SetItemTextColour(at, GREY)
            self.entries.append((r, None))
            for fact in r["facts"]:
                at = self.physics.GetItemCount()
                self.physics.InsertItem(at, "")
                self.physics.SetItem(at, 1, fact["line"])
                self.physics.SetItemTextColour(at, RED if fact["error"] else AMBER)
                self.entries.append((r, None))
            for f in r["fields"]:
                at = self.physics.GetItemCount()
                field, source, flock = shim.field_line(f)
                self.physics.InsertItem(at, "")
                self.physics.SetItem(at, 1, field + flock)
                self.physics.SetItem(at, 2, source)
                if f["state"] == "absent":
                    self.physics.SetItemTextColour(at, GREY)
                self.entries.append((r, f))
        if s.show and s.show.get("ok"):
            e = s.show["editable"]
            self.status.SetStatusText(f"{e['fields']} of {e['of']} field(s) editable; closure {s.show['closure']['sha'][:12]}")
        self.panel.Layout()

    def draw_findings(self):
        """The last check's findings (P1's rows), its summary and notes, and the time each step took."""
        self.findings.DeleteAllItems()
        result = self.s.findings
        if result is None:
            return
        for row in result.rows:
            at = self.findings.GetItemCount()
            self.findings.InsertItem(at, row["who"])
            for i, (name, _) in enumerate(FINDING_COLUMNS[1:], start=1):
                self.findings.SetItem(at, i, str(row.get(name) or ""))
        head = [result.summary] + result.notes
        if result.action == "Verify physics":
            head.append("Verdicts: live board, saved sheet and project. Verify physics re-runs KiCad's DRC.")
        self.notes.ChangeValue("\n".join(h for h in head if h))
        self.status.SetStatusText(" ".join(f"{k} {v} ms" for k, v in result.timing_ms.items()))

    def reload(self):
        with wx.BusyCursor():
            self.s.refresh()
            self.s.check_unsaved()
        self.draw()

    def handle(self, request):
        """A request: the Physics window's new scope, shown on the Physics tab, or a check run in the window (shown on
        the Findings tab); the window comes to the front."""
        self.s.apply(request)
        if request["action"] == "window":
            self.reload()
            self.book.SetSelection(PHYSICS_TAB)
        else:
            self.guarded({"verify": self.on_verify, "full": self.on_full, "sync": self.on_sync}[request["action"]])
        bring_to_front(self)

    # Polling: its KiCad, requests, and the files the rows read (§34.3.1, §34.3.3).

    def on_poll(self):
        """A poll, and the window's end once the KiCad that opened it is gone: found by the poll, or by the session's
        watch while a call was in flight (the call's failure is then that, and not said)."""
        try:
            self.poll()
        except STOPS + (sessions.Gone,):
            if self.s.gone is None:
                raise
            self.end(self.s.gone)

    def poll(self):
        """Its KiCad first; while KiCad does not answer, nothing more is asked. Then requests; then a file the rows
        read changed (the rows read again, the edits judged again), or else a modified flag of KiCad's changed (the
        edits judged again): §34.3.3's "unsaved edits" while KiCad holds them."""
        self.s.reach()
        for request in sessions.take_requests(self.s.project):
            self.handle(request)
        if not self.s.pcbc:
            return
        if self.s.changed():
            self.reload()
        elif self.s.edits_changed():
            with wx.BusyCursor():
                self.s.check_unsaved()
            self.draw()

    # The selection.

    def selected(self):
        at = self.physics.GetFirstSelected()
        if at < 0:
            raise shim.Stop("select a row first")
        return self.entries[at]

    # The writes, each followed by the rules write (§34.3.4).

    def written(self, doc, rules):
        if doc.get("ok"):
            said = f"wrote {doc.get('at') or doc.get('physics')}"
            if rules is not None:
                said += "; " + (rules.summary or "") + ("; " + "; ".join(rules.notes) if rules.notes else "")
            self.say(said)
            self.notes.ChangeValue(said)
        else:
            lines = shim.facts_said(doc)
            self.say(lines[0] if lines else "pcbc refused the write")
            ask(self, "\n".join(lines) or "pcbc refused the write", "pcbc: not written", wx.OK | wx.ICON_WARNING)
        self.s.check_unsaved()
        self.draw()

    def on_set(self):
        row, field = self.selected()
        if field is None:
            raise shim.Stop("select one of the statement's fields to set it")
        if not field["editable"]:
            raise shim.Stop(f"{row['id']} {field['name']} is read-only: {field['read_only']}")
        expect = self.s.expect()
        with SetDialog(self, row, field) as d:
            if modal(d) != wx.ID_OK:
                return
            value, cite = d.answer
        self.written(*self.s.set_field(row["id"], field, value, cite, expect))

    def on_add(self):
        expect = self.s.expect()
        with AddDialog(self, self.s.offers(), shim.statements(self.s.lang)) as d:
            if modal(d) != wx.ID_OK:
                return
            statement, positionals, fields, source = d.answer
        self.written(*self.s.add(statement, positionals, fields, source, expect))

    def on_remove(self):
        row, _ = self.selected()
        expect = self.s.expect()
        question = f"Remove {row['id']} ({row['at']}) from the physics file? Under the commit gate a requirement removed is baseline.requirement_removed (W)."
        if ask(self, question, "pcbc: remove", wx.YES_NO | wx.ICON_QUESTION) == wx.ID_YES:
            self.written(*self.s.remove(row["id"], expect))

    def on_init(self):
        self.written(*self.s.init())

    def on_accept(self):
        self.written(*self.s.accept())

    def on_errors(self):
        """Every error of the physics file no row shows; the banners say the first few."""
        lines = [shim.fact_line(f) for f in (self.s.show or {}).get("unbound", [])]
        listing(self, "pcbc: the physics file's errors", f"The physics file has {len(lines)} error(s) no row shows:", lines)

    # The checks, in the window.

    def ran(self, check):
        """A check in the window: its findings shown, the rows read again (their verdicts are its record's)."""
        with wx.BusyCursor():
            check()
        self.reload()
        self.draw_findings()
        self.book.SetSelection(FINDINGS_TAB)

    def on_verify(self):
        self.ran(self.s.verify)

    def on_full(self):
        self.ran(self.s.full)

    def on_sync(self):
        self.ran(lambda: self.s.sync(lambda lines: approve(self, lines)))

    # Scope and jumps.

    def on_whole(self):
        self.s.scope = shim.empty_scope()
        self.reload()

    def on_jump(self):
        try:
            if self.book.GetSelection() == FINDINGS_TAB:
                at = self.findings.GetFirstSelected()
                if at < 0:
                    raise shim.Stop("select a finding first")
                self.say(f"focused {self.s.jump_finding(self.s.findings.rows[at])} item(s)")
                return
            row, _ = self.selected()
            self.say(f"focused {self.s.jump(row['names'])} item(s) of {row['id']}")
        except Refused as e:
            self.say(shim.refusal(e.command, e.status, e.message))

    def on_pick(self):
        if self.pick_toggle.GetValue():
            self.order = []
            self.pick_timer.Start(int(sessions.PICK_S * 1000))
            self.say("Pick in order: click the Path's pads in feed order; press Pick in order again to stop")
        else:
            self.pick_timer.Stop()
            self.reload()

    def on_pick_poll(self):
        try:
            self.order, nets = self.s.pick(self.order)
        except Refused as e:
            self.say(shim.refusal(e.command, e.status, e.message))
            return
        self.s.scope = {**self.s.scope, "pads": self.order, "pad_nets": {**self.s.scope["pad_nets"], **nets}}
        self.scope_text.SetLabel(shim.scope_line(self.s.scope))

    def on_locate(self):
        with wx.FileDialog(self, "Locate pcbc", style=wx.FD_OPEN | wx.FD_FILE_MUST_EXIST) as d:
            if d.ShowModal() != wx.ID_OK:
                return
            chosen = d.GetPath()
        sessions.save_pcbc(self.s.client, chosen)
        self.s.pcbc, self.s.why = chosen, None
        self.reload()

    def end(self, why):
        """The window's KiCad is gone (§34.3.1): said once, the lock freed at once, so the next press of an action
        becomes a new window, and the window closed, which ends its process. A dialog of the window's that is open is
        cancelled first, and the window closes at the next poll."""
        if not self.ended:
            self.ended = True
            self.failing.clear()
            self.say(f"the physics window ends: {why}")
            self.pick_timer.Stop()
            self.free_lock()
        dialogs = [c for c in self.GetChildren() if isinstance(c, wx.Dialog) and c.IsModal()]
        for d in dialogs:
            d.EndModal(wx.ID_CANCEL)
        if not dialogs:
            self.Close()

    def free_lock(self):
        if self.lock is not None:
            self.lock.close()
            self.lock = None

    def on_close(self, event):
        self.timer.Stop()
        self.pick_timer.Stop()
        self.free_lock()
        event.Skip()


def message(text):
    """A stop before the window exists, shown on its own."""
    wx.App(False)
    wx.MessageBox(text, "pcbc", wx.OK | wx.ICON_INFORMATION)


def run(s, lock, request):
    """The window: made, given its first request, shown at the front, polled and its KiCad watched until the owner
    closes it or that KiCad is gone (§34.3.1, `s.gone` then says why)."""
    app = wx.App(False)
    w = PhysicsWindow(s, lock)
    w.timer.Start(int(sessions.POLL_S * 1000))
    w.handle(request)
    s.watch_kicad()
    app.MainLoop()
