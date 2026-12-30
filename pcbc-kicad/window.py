# SPDX-License-Identifier: GPL-3.0-or-later
"""The physics window (docs/rust-architecture.md §34.3, docs/window-redesign.md): wxPython in the action's own process
(KiCad's wx is another process's, §34.3.1). It draws one document, the session's `shim.state_doc`, posted to it with
`wx.CallAfter`, and decides nothing; every button goes through the session's one `dispatch`. Five regions: A, the top
bar; B, the attention list; C, the notebook of Requirements (a native tree), Findings and Activity; D, the detail of
the selection, where every edit happens, inline; E, the run strip. Native controls only, so accessibility reads every
row and cell; no button opens a modal (Locate's file dialog aside), so a press returns at once."""
import ctypes
import ctypes.util
import sys
import time
import traceback

import wx
import wx.dataview as dv

import session as sessions
import shim
from kiapi.client import Refused, Unanswered

STOPS = (shim.Stop, Refused, Unanswered)
SIZE = (1500, 860)
TABS = ("requirements", "findings", "activity")
# Column widths, in points. The tree reads as physical requirements (the owner, 2026-11-29): what each requires, what
# was measured, the status and who judged it; pcbc's reason and the place in the physics file are the detail pane's.
# The widths are set for the owner's narrowest display, NARROWEST pt wide, with the sash at SASH of the width (the
# owner, 2026-12-03: "widen the column"). There a top-level row of Requirement holds 323 pt of words: every statement
# of at most two stations that buck and the owner's EdgeBoard state, the longest "Path on SW: U1.SW (TPS54202DDCR) →
# L1.1 (15uH)" at 316 pt. A longer row ends in "…" and the detail pane's head gives the whole words. A chain of three
# stations or a numbered second statement ("… #2") keeps the kind, the net and the first part with its value. A Path
# on a long hierarchical net keeps the kind, the net and the first part, and cuts inside its value. Status holds the
# longest counts ("1 not checked, 4 owed, 2 GAP", in bold), Required and Measured a limit or a measure with its unit,
# and By, the last column, which takes only the room left, its longest word ("statement"). A cell needs its words'
# width and 4 pt, or 13 pt in a top-level row of Requirement, for the disclosure triangle; AppKit draws each column
# 17 pt wider than its width. The owner can widen any column or drag the sash.
SASH = 0.68
TREE_COLUMNS = [("Requirement", 336), ("Required", 110), ("Measured", 90), ("Status", 200), ("By", 110)]
NARROWEST = 1372
PICK_HINT = "Click the pads in the board in feed order; press Pick pads in order again to stop."
FINDING_COLUMNS = [("Severity", 55), ("From", 75), ("Code", 120), ("Requirement", 140), ("Measured vs limit", 120), ("Text", 560), ("Place", 240)]
ACTIVITY_COLUMNS = [("Time", 75), ("By", 120), ("Action", 260), ("Result", 760), ("Took", 70)]
FROM_CHOICES = ["All", "pcbc", "KiCad DRC", "KiCad ERC"]
FILTER_CHOICES = [("all", "All"), ("attention", "Needs attention")]
ACTION_BUTTONS = {"sync": "Sync rules", "accept": "Accept", "init": "Create physics file", "check": "Check", "locate": "Locate pcbc", "errors": "Show all", "review": "Review", "routed": "Done"}
# Dark-mode variants of shim.COLOURS (the doc names the light ones only): each lighter, to keep its contrast on a dark
# background.
DARK = {"red": (255, 120, 120), "amber": (235, 175, 70), "grey": (165, 165, 165), "green": (90, 205, 130)}
PAGES = ("empty", "check", "input", "statement", "finding", "add", "sync", "errors", "text")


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


def _objc():
    objc = ctypes.cdll.LoadLibrary(ctypes.util.find_library("objc"))
    objc.objc_getClass.restype = ctypes.c_void_p
    objc.sel_registerName.restype = ctypes.c_void_p
    return objc


def bring_to_front(frame):
    """The window raised and its application made active: wx raises a frame within its application only, so on macOS
    the application asks AppKit to activate it (`NSApp activateIgnoringOtherApps:`)."""
    frame.Show()
    frame.Iconize(False)
    frame.Raise()
    if sys.platform == "darwin":
        objc = _objc()
        send = ctypes.CFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)(ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value)
        app = send(objc.objc_getClass(b"NSApplication"), objc.sel_registerName(b"sharedApplication"))
        activate = ctypes.CFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_bool)(ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value)
        activate(app, objc.sel_registerName(b"activateIgnoringOtherApps:"), True)


def ax_element(handle):
    """The accessibility element AX clients see for a native view: the view, or, for a control AppKit leaves to its
    cell (a button, a text field), that cell (`NSAccessibilityUnignoredDescendant`)."""
    appkit = ctypes.cdll.LoadLibrary("/System/Library/Frameworks/AppKit.framework/AppKit")
    appkit.NSAccessibilityUnignoredDescendant.restype = ctypes.c_void_p
    appkit.NSAccessibilityUnignoredDescendant.argtypes = [ctypes.c_void_p]
    return appkit.NSAccessibilityUnignoredDescendant(handle) or handle


def ax(win, ident, label=None):
    """A control named for accessibility (§5): `accessibilityIdentifier` and `accessibilityLabel` set through the
    Objective-C runtime (wx sets neither) on its native view and on the element AX clients see for it (a button's or a
    text field's cell, measured: the view itself is ignored), and its tooltip, which macOS gives as AXHelp."""
    win.SetToolTip(label or ident)
    if sys.platform != "darwin":
        return
    objc = _objc()
    handle = win.GetHandle()
    if not handle:
        return
    msg = ctypes.cast(objc.objc_msgSend, ctypes.c_void_p).value
    make = ctypes.PYFUNCTYPE(ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_char_p)(msg)
    give = ctypes.PYFUNCTYPE(None, ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p)(msg)
    string = objc.objc_getClass(b"NSString")
    utf8 = objc.sel_registerName(b"stringWithUTF8String:")
    for target in dict.fromkeys((handle, ax_element(handle))):
        give(target, objc.sel_registerName(b"setAccessibilityIdentifier:"), make(string, utf8, ident.encode("utf-8")))
        if label:
            give(target, objc.sel_registerName(b"setAccessibilityLabel:"), make(string, utf8, label.encode("utf-8")))


def colour(name):
    """A word's colour (shim.COLOURS), its dark variant when the system draws dark."""
    if name is None:
        return None
    dark = wx.SystemSettings.GetAppearance().IsDark()
    return wx.Colour(*(DARK if dark else shim.COLOURS)[name])


def readonly(parent, lines=1, ident=None):
    """A read-only text: its words sit in AXValue, and can be copied (§5 Accessibility)."""
    style = wx.TE_READONLY | wx.BORDER_NONE | (wx.TE_MULTILINE if lines > 1 else 0)
    t = wx.TextCtrl(parent, style=style)
    t.SetBackgroundColour(parent.GetBackgroundColour())
    if lines > 1:
        t.SetMinSize((-1, t.GetCharHeight() * lines + 6))
    if ident:
        ax(t, ident)
    return t


class Key:
    """A tree item's object: the row's stable key, one object per key so wx's item stays the same."""

    def __init__(self, key):
        self.key = key


class TreeModel(dv.PyDataViewModel):
    """The Requirements tree's model (§6): nodes keyed by the document's stable keys, told to the native control by
    `shim.tree_diff`, item by item, never cleared."""

    def __init__(self):
        super().__init__()
        self.nodes = {}
        self.kids = {None: []}
        self.keys = {}
        self.order = []

    def item(self, key):
        if key is None:
            return dv.NullDataViewItem
        if key not in self.keys:
            self.keys[key] = Key(key)
        return self.ObjectToItem(self.keys[key])

    def key(self, item):
        return self.ItemToObject(item).key if item else None

    def GetColumnCount(self):
        return len(TREE_COLUMNS)

    def GetColumnType(self, col):
        return "string"

    def IsContainer(self, item):
        return not item or bool(self.kids.get(self.key(item)))

    def HasContainerColumns(self, item):
        return True

    def GetParent(self, item):
        node = self.nodes.get(self.key(item))
        return self.item(node["parent"]) if node and node["parent"] is not None else dv.NullDataViewItem

    def GetChildren(self, parent, children):
        for k in self.kids.get(self.key(parent), []):
            children.append(self.item(k))
        return len(self.kids.get(self.key(parent), []))

    def GetValue(self, item, col):
        node = self.nodes.get(self.key(item))
        return node["cols"][col] if node else ""

    def SetValue(self, value, item, col):
        return False

    def GetAttr(self, item, col, attr):
        node = self.nodes.get(self.key(item))
        if not node:
            return False
        look = node["looks"][col]
        if not (look["colour"] or look["bold"] or look["italic"]):
            return False
        if look["colour"]:
            attr.SetColour(colour(look["colour"]))
        attr.SetBold(look["bold"])
        attr.SetItalic(look["italic"])
        return True

    def update(self, new):
        """The tree made `new` (`shim.tree_nodes`) in place: deleted rows first (children before parents), then added
        ones each at its place among its siblings (parents first), then changed ones; selection, expansion and scroll
        of what stays are kept. Returns the keys added."""
        ops = shim.tree_diff(self.order, new)
        for key, parent in ops["deleted"]:
            if key in self.kids.get(parent, []):
                self.kids[parent].remove(key)
            self.nodes.pop(key, None)
            self.kids.pop(key, None)
            self.ItemDeleted(self.item(parent), self.item(key))
            self.keys.pop(key, None)
        final = {}
        for n in new:
            final.setdefault(n["parent"], []).append(n["key"])
        place = {k: i for seq in final.values() for i, k in enumerate(seq)}
        by = {n["key"]: n for n in new}
        for key, parent in ops["added"]:
            seq = self.kids.setdefault(parent, [])
            at = sum(1 for k in seq if place.get(k, 0) < place[key])
            seq.insert(at, key)
            self.nodes[key] = by[key]
            self.kids.setdefault(key, [])
            self.ItemAdded(self.item(parent), self.item(key))
        for n in new:
            self.nodes[n["key"]] = n
        for key in ops["changed"]:
            self.ItemChanged(self.item(key))
        self.order = new
        return [k for k, _ in ops["added"]]


class PhysicsWindow(wx.Frame):
    """The project's physics window: one document drawn in five regions (docs/window-redesign.md §1)."""

    def __init__(self, s, lock=None):
        pos, size = fit(SIZE, pointer_area())
        super().__init__(None, title=f"pcbc physics — {s.project}", pos=pos, size=size)
        self.s = s
        self.lock = lock
        self.ended = False
        self.failing = {}
        self.doc = None
        self.received = time.monotonic()
        self.attention = None
        self.finding_rows = []
        self.finding_sig = None
        self.activity_shown = 0
        self.selected = None
        self.page = "empty"
        self.bound = None
        self.pending = None
        self.add_expect = None
        self.order = []
        self.seen = set()
        self.opened = set()
        self.question_seen = None
        panel = wx.Panel(self)
        self.panel = panel
        sizer = wx.BoxSizer(wx.VERTICAL)
        sizer.Add(self._top_bar(panel), 0, wx.EXPAND | wx.ALL, 6)
        self.attention_box = wx.BoxSizer(wx.VERTICAL)
        sizer.Add(self.attention_box, 0, wx.EXPAND | wx.LEFT | wx.RIGHT, 6)
        self.split = wx.SplitterWindow(panel, style=wx.SP_LIVE_UPDATE | wx.SP_3D)
        self.split.SetMinimumPaneSize(240)
        self.book = wx.Notebook(self.split)
        self._requirements(self.book)
        self._findings(self.book)
        self._activity(self.book)
        # A page wider than the pane scrolls sideways rather than losing its right edge: Pair's Add form at NARROWEST
        # once a vertical scroller takes the pane's width, and the widest forms in a narrower window or with the sash
        # dragged right.
        self.detail = wx.ScrolledWindow(self.split, style=wx.VSCROLL | wx.HSCROLL)
        self.detail.SetScrollRate(12, 12)
        self._detail(self.detail)
        self.split.SplitVertically(self.book, self.detail, int(size[0] * SASH))
        sizer.Add(self.split, 1, wx.EXPAND | wx.LEFT | wx.RIGHT, 6)
        sizer.Add(self._run_strip(panel), 0, wx.EXPAND | wx.ALL, 6)
        panel.SetSizer(sizer)
        self.timer = wx.Timer(self)
        self.Bind(wx.EVT_TIMER, lambda _e: self.guarded(self.on_poll, "poll"), self.timer)
        self.pick_timer = wx.Timer(self)
        self.Bind(wx.EVT_TIMER, lambda _e: self.guarded(self.on_pick_poll, "pick"), self.pick_timer)
        self.Bind(wx.EVT_CLOSE, self.on_close)
        self.book.Bind(wx.EVT_NOTEBOOK_PAGE_CHANGED, self.on_tab)

    # A: the top bar. Its labels never change.

    def _top_bar(self, parent):
        bar = wx.BoxSizer(wx.HORIZONTAL)
        self.buttons = {}
        for key, label, ident in (("check", "Check", "pcbc.action.check"), ("sync", "Sync rules", "pcbc.action.sync")):
            b = wx.Button(parent, label=label)
            b.Bind(wx.EVT_BUTTON, lambda _e, k=key: self.guarded(lambda: self.press(k)))
            ax(b, ident, label)
            bar.Add(b, 0, wx.RIGHT, 4)
            self.buttons[key] = b
        bar.Add(wx.StaticLine(parent, style=wx.LI_VERTICAL), 0, wx.EXPAND | wx.LEFT | wx.RIGHT, 6)
        self.scope_text = wx.StaticText(parent, label="Scope: whole file")
        self.scope_text.SetToolTip(shim.SCOPE_HINT)
        bar.Add(self.scope_text, 0, wx.ALIGN_CENTER_VERTICAL | wx.RIGHT, 6)
        whole = wx.Button(parent, label="Whole file")
        whole.Bind(wx.EVT_BUTTON, lambda _e: self.guarded(self.on_whole))
        ax(whole, "pcbc.scope.whole", "Whole file")
        whole.SetToolTip(shim.SCOPE_HINT)
        self.buttons["whole"] = whole
        bar.Add(whole, 0, wx.RIGHT, 4)
        bar.Add(wx.StaticLine(parent, style=wx.LI_VERTICAL), 0, wx.EXPAND | wx.LEFT | wx.RIGHT, 6)
        add = wx.Button(parent, label="Add requirement…")
        add.Bind(wx.EVT_BUTTON, lambda _e: self.guarded(self.on_add))
        ax(add, "pcbc.action.add", "Add requirement…")
        self.buttons["add"] = add
        bar.Add(add, 0, wx.RIGHT, 4)
        bar.AddStretchSpacer()
        bar.Add(wx.StaticText(parent, label="Show"), 0, wx.ALIGN_CENTER_VERTICAL | wx.RIGHT, 4)
        self.filter = wx.Choice(parent, choices=[label for _, label in FILTER_CHOICES])
        self.filter.SetSelection(0)
        self.filter.Bind(wx.EVT_CHOICE, lambda _e: self.guarded(self.on_filter))
        ax(self.filter, "pcbc.filter", "Show")
        bar.Add(self.filter, 0)
        return bar

    # C: the notebook.

    def _requirements(self, book):
        self.tree = dv.DataViewCtrl(book, style=dv.DV_ROW_LINES | dv.DV_VERT_RULES | dv.DV_SINGLE)
        self.model = TreeModel()
        self.tree.AssociateModel(self.model)
        for i, (name, width) in enumerate(TREE_COLUMNS):
            self.tree.AppendTextColumn(name, i, width=width, mode=dv.DATAVIEW_CELL_INERT)
        self.tree.GetColumn(0).GetRenderer().EnableEllipsize(wx.ELLIPSIZE_END)
        self.tree.Bind(dv.EVT_DATAVIEW_SELECTION_CHANGED, lambda _e: self.guarded(self.on_tree_select))
        self.tree.Bind(dv.EVT_DATAVIEW_ITEM_ACTIVATED, lambda _e: self.guarded(self.on_tree_activate))
        self.tree.Bind(dv.EVT_DATAVIEW_ITEM_EXPANDED, lambda e: self.opened.add(self.model.key(e.GetItem())))
        self.tree.Bind(dv.EVT_DATAVIEW_ITEM_COLLAPSED, lambda e: self.opened.discard(self.model.key(e.GetItem())))
        self.tree.Bind(wx.EVT_CHAR_HOOK, self.on_tree_key)
        ax(self.tree, "pcbc.requirements", "Requirements")
        book.AddPage(self.tree, "Requirements")

    def _findings(self, book):
        page = wx.Panel(book)
        s = wx.BoxSizer(wx.VERTICAL)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.findings_head = wx.StaticText(page, label="No Check record yet")
        row.Add(self.findings_head, 1, wx.ALIGN_CENTER_VERTICAL)
        row.Add(wx.StaticText(page, label="From"), 0, wx.ALIGN_CENTER_VERTICAL | wx.RIGHT, 4)
        self.finding_from = wx.Choice(page, choices=FROM_CHOICES)
        self.finding_from.SetSelection(0)
        self.finding_from.Bind(wx.EVT_CHOICE, lambda _e: self.guarded(lambda: self.draw_findings(force=True)))
        ax(self.finding_from, "pcbc.findings.from", "From")
        row.Add(self.finding_from, 0)
        s.Add(row, 0, wx.EXPAND | wx.ALL, 4)
        self.findings = dv.DataViewListCtrl(page, style=dv.DV_ROW_LINES | dv.DV_SINGLE)
        for name, width in FINDING_COLUMNS:
            self.findings.AppendTextColumn(name, width=width)
        self.findings.GetColumn([name for name, _ in FINDING_COLUMNS].index("Requirement")).GetRenderer().EnableEllipsize(wx.ELLIPSIZE_END)
        self.findings.Bind(dv.EVT_DATAVIEW_SELECTION_CHANGED, lambda _e: self.guarded(self.on_finding_select))
        self.findings.Bind(dv.EVT_DATAVIEW_ITEM_ACTIVATED, lambda _e: self.guarded(self.on_jump))
        ax(self.findings, "pcbc.findings", "Findings")
        s.Add(self.findings, 1, wx.EXPAND)
        page.SetSizer(s)
        book.AddPage(page, "Findings")

    def _activity(self, book):
        self.activity = dv.DataViewListCtrl(book, style=dv.DV_ROW_LINES | dv.DV_SINGLE)
        for name, width in ACTIVITY_COLUMNS:
            self.activity.AppendTextColumn(name, width=width)
        ax(self.activity, "pcbc.activity", "Activity")
        book.AddPage(self.activity, "Activity")

    # D: the detail pane, a page per kind of selection.

    def _wrapped(self, parent, sizer, bold=False):
        t = wx.StaticText(parent, label="")
        if bold:
            t.SetFont(t.GetFont().Bold())
        sizer.Add(t, 0, wx.EXPAND | wx.BOTTOM, 4)
        self.wraps.append(t)
        return t

    def _button(self, parent, sizer, label, ident, handler):
        b = wx.Button(parent, label=label)
        b.Bind(wx.EVT_BUTTON, lambda _e: self.guarded(handler))
        ax(b, ident, label)
        sizer.Add(b, 0, wx.RIGHT, 4)
        return b

    def _detail(self, scrolled):
        self.wraps = []
        self.wrapped = {}
        self.pages = wx.Simplebook(scrolled)
        self.page_index = {}
        for name in PAGES:
            p = wx.Panel(self.pages)
            p.SetSizer(wx.BoxSizer(wx.VERTICAL))
            getattr(self, f"_page_{name}")(p, p.GetSizer())
            self.page_index[name] = self.pages.GetPageCount()
            self.pages.AddPage(p, name)
        s = wx.BoxSizer(wx.VERTICAL)
        s.Add(self.pages, 1, wx.EXPAND | wx.ALL, 8)
        scrolled.SetSizer(s)
        scrolled.Bind(wx.EVT_SIZE, self.on_detail_size)

    def _page_empty(self, p, s):
        self._wrapped(p, s).SetLabel("Select a row: its detail shows here.")

    def _page_text(self, p, s):
        self.text_head = self._wrapped(p, s, bold=True)
        self.text_body = readonly(p, 8)
        s.Add(self.text_body, 1, wx.EXPAND)

    def _page_check(self, p, s):
        self.check_head = self._wrapped(p, s, bold=True)
        self.check_word = self._wrapped(p, s, bold=True)
        self.check_limits = self._wrapped(p, s)
        s.Add(wx.StaticText(p, label="pcbc's reason"), 0)
        self.check_reason = readonly(p, 4)
        s.Add(self.check_reason, 0, wx.EXPAND | wx.BOTTOM, 6)
        self.check_more = readonly(p, 8)
        s.Add(self.check_more, 1, wx.EXPAND | wx.BOTTOM, 6)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self._button(p, row, "Jump", "pcbc.detail.jump", self.on_jump)
        s.Add(row, 0)

    def _page_input(self, p, s):
        self.in_head = self._wrapped(p, s, bold=True)
        self.in_chip = self._wrapped(p, s)
        self.in_doc = self._wrapped(p, s)
        self.in_type = self._wrapped(p, s)
        self.in_lock = self._wrapped(p, s)
        grid = wx.FlexGridSizer(cols=3, vgap=6, hgap=6)
        grid.AddGrowableCol(1)
        grid.Add(wx.StaticText(p, label="Value"), 0, wx.ALIGN_TOP | wx.TOP, 4)
        box = wx.BoxSizer(wx.VERTICAL)
        self.in_value = wx.TextCtrl(p, style=wx.TE_PROCESS_ENTER)
        self.in_lines = wx.TextCtrl(p, style=wx.TE_MULTILINE, size=(-1, 90))
        self.in_choice = wx.Choice(p)
        for c in (self.in_value, self.in_lines, self.in_choice):
            box.Add(c, 0, wx.EXPAND)
            ax(c, "pcbc.detail.value", "Value")
        self.in_value.Bind(wx.EVT_TEXT, self.on_form_edit)
        self.in_lines.Bind(wx.EVT_TEXT, self.on_form_edit)
        self.in_choice.Bind(wx.EVT_CHOICE, self.on_form_edit)
        grid.Add(box, 1, wx.EXPAND)
        self.in_unit = wx.StaticText(p, label="")
        grid.Add(self.in_unit, 0, wx.ALIGN_TOP | wx.TOP, 4)
        grid.Add(wx.StaticText(p, label="Source"), 0, wx.ALIGN_CENTER_VERTICAL)
        self.in_source = wx.TextCtrl(p)
        self.in_source.Bind(wx.EVT_TEXT, self.on_form_edit)
        ax(self.in_source, "pcbc.detail.source", "Source")
        grid.Add(self.in_source, 1, wx.EXPAND)
        grid.Add((0, 0))
        s.Add(grid, 0, wx.EXPAND | wx.BOTTOM, 4)
        self.in_required = self._wrapped(p, s)
        self.in_now = self._wrapped(p, s)
        self.in_use = wx.Button(p, label="Use the source now")
        self.in_use.Bind(wx.EVT_BUTTON, lambda _e: self.guarded(self.on_use_source))
        ax(self.in_use, "pcbc.detail.use_source", "Use the source now")
        s.Add(self.in_use, 0, wx.BOTTOM, 6)
        self.in_conflict = self._wrapped(p, s)
        self.in_conflict.SetForegroundColour(colour("amber"))
        self.in_again = wx.Button(p, label="Start again")
        self.in_again.Bind(wx.EVT_BUTTON, lambda _e: self.guarded(self.on_revert))
        s.Add(self.in_again, 0, wx.BOTTOM, 6)
        self.in_refused = readonly(p, 3)
        self.in_refused.SetForegroundColour(colour("red"))
        s.Add(self.in_refused, 0, wx.EXPAND | wx.BOTTOM, 6)
        self.in_refused.Hide()
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.in_set = self._button(p, row, "Set ⌘⏎", "pcbc.detail.set", self.on_set)
        self.in_gap = self._button(p, row, "GAP", "pcbc.detail.gap", lambda: self.on_set("GAP"))
        self.in_remove = self._button(p, row, "Remove field", "pcbc.detail.remove_field", lambda: self.on_set("-"))
        self._button(p, row, "Revert", "pcbc.detail.revert", self.on_revert)
        s.Add(row, 0)
        p.Bind(wx.EVT_CHAR_HOOK, self.on_form_key)

    def _page_statement(self, p, s):
        self.st_head = self._wrapped(p, s, bold=True)
        self.st_rollup = self._wrapped(p, s)
        self.st_lock = self._wrapped(p, s)
        self.st_body = readonly(p, 6)
        s.Add(self.st_body, 1, wx.EXPAND | wx.BOTTOM, 6)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self._button(p, row, "Jump", "pcbc.detail.jump", self.on_jump)
        self.st_ask = self._button(p, row, "Remove requirement…", "pcbc.detail.remove", self.on_remove_ask)
        s.Add(row, 0, wx.BOTTOM, 6)
        self.st_confirm = self._wrapped(p, s)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.st_yes = self._button(p, row, "Remove", "pcbc.detail.remove", lambda: self.on_remove_answer(True))
        self.st_no = self._button(p, row, "Keep", "pcbc.detail.keep", lambda: self.on_remove_answer(False))
        s.Add(row, 0)

    def _page_finding(self, p, s):
        self.fi_head = self._wrapped(p, s, bold=True)
        self.fi_body = readonly(p, 10)
        s.Add(self.fi_body, 1, wx.EXPAND | wx.BOTTOM, 6)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self._button(p, row, "Jump", "pcbc.detail.jump", self.on_jump)
        s.Add(row, 0)

    def _page_add(self, p, s):
        self._wrapped(p, s, bold=True).SetLabel("Add requirement")
        self.add_kind = wx.Choice(p)
        # An offer names its pads ("Path(5V, L1:2, C_OUT1:1, …)") and can be wider than the pane: the menu takes the
        # page's width and no more, cutting the chosen offer's words; its list shows each offer whole.
        self.add_kind.SetMinSize((0, -1))
        self.add_kind.Bind(wx.EVT_CHOICE, lambda _e: self.guarded(self.on_add_kind))
        s.Add(self.add_kind, 0, wx.EXPAND | wx.BOTTOM, 4)
        self.add_doc = self._wrapped(p, s)
        s.Add(wx.StaticText(p, label="Stations, in order"), 0)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.add_stations = wx.ListBox(p, size=(-1, 110))
        row.Add(self.add_stations, 1, wx.EXPAND)
        side = wx.BoxSizer(wx.VERTICAL)
        for label, handler in (("Up", lambda: self.on_station_move(-1)), ("Down", lambda: self.on_station_move(1)), ("Delete", self.on_station_delete)):
            b = wx.Button(p, label=label)
            b.Bind(wx.EVT_BUTTON, lambda _e, h=handler: self.guarded(h))
            side.Add(b, 0, wx.BOTTOM, 4)
        row.Add(side, 0, wx.LEFT, 6)
        s.Add(row, 0, wx.EXPAND | wx.BOTTOM, 4)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.add_entry = wx.TextCtrl(p, style=wx.TE_PROCESS_ENTER)
        self.add_entry.SetHint("net, REF:NUMBER or part, Enter")
        self.add_entry.SetMinSize(self.add_entry.GetSizeFromTextSize(self.add_entry.GetTextExtent(self.add_entry.GetHint()).x))
        self.add_entry.Bind(wx.EVT_TEXT_ENTER, lambda _e: self.guarded(self.on_station_append))
        row.Add(self.add_entry, 1, wx.EXPAND | wx.RIGHT, 6)
        self.pick_toggle = wx.ToggleButton(p, label="Pick pads in order")
        self.pick_toggle.Bind(wx.EVT_TOGGLEBUTTON, lambda _e: self.guarded(self.on_pick))
        row.Add(self.pick_toggle, 0)
        s.Add(row, 0, wx.EXPAND | wx.BOTTOM, 6)
        self.add_pick_hint = self._wrapped(p, s)
        self.add_grid = wx.FlexGridSizer(cols=3, vgap=4, hgap=6)
        self.add_grid.AddGrowableCol(1)
        s.Add(self.add_grid, 0, wx.EXPAND | wx.BOTTOM, 6)
        self.add_fields = []
        row = wx.BoxSizer(wx.HORIZONTAL)
        row.Add(wx.StaticText(p, label="Source"), 0, wx.ALIGN_CENTER_VERTICAL | wx.RIGHT, 6)
        self.add_source = wx.TextCtrl(p)
        self.add_source.SetHint("where its numbers come from (required)")
        ax(self.add_source, "pcbc.detail.source", "Source")
        row.Add(self.add_source, 1, wx.EXPAND)
        s.Add(row, 0, wx.EXPAND | wx.BOTTOM, 6)
        self.add_refused = readonly(p, 3)
        self.add_refused.SetForegroundColour(colour("red"))
        s.Add(self.add_refused, 0, wx.EXPAND | wx.BOTTOM, 6)
        self.add_refused.Hide()
        row = wx.BoxSizer(wx.HORIZONTAL)
        self._button(p, row, "Add", "pcbc.detail.add", self.on_add_send)
        self._button(p, row, "Cancel", "pcbc.detail.cancel", self.on_add_cancel)
        s.Add(row, 0)
        self.add_page = p

    def _page_sync(self, p, s):
        self._wrapped(p, s, bold=True).SetLabel(shim.SYNC_INTRO)
        self.sy_list = readonly(p, 10)
        s.Add(self.sy_list, 1, wx.EXPAND | wx.BOTTOM, 6)
        self.sy_warning = self._wrapped(p, s)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self._button(p, row, "Apply", "pcbc.detail.apply", lambda: self.on_sync_answer(True))
        self._button(p, row, "Discard", "pcbc.detail.discard", lambda: self.on_sync_answer(False))
        s.Add(row, 0)

    def _page_errors(self, p, s):
        self.er_head = self._wrapped(p, s, bold=True)
        self.er_body = readonly(p, 20)
        s.Add(self.er_body, 1, wx.EXPAND)

    # E: the run strip, in place of wx's status bar.

    def _run_strip(self, parent):
        s = wx.BoxSizer(wx.VERTICAL)
        row = wx.BoxSizer(wx.HORIZONTAL)
        self.run_line = readonly(parent, ident="pcbc.run")
        row.Add(self.run_line, 1, wx.ALIGN_CENTER_VERTICAL)
        self.gauge = wx.Gauge(parent, range=3, size=(120, -1))
        row.Add(self.gauge, 0, wx.ALIGN_CENTER_VERTICAL | wx.LEFT, 6)
        self.spinner = wx.ActivityIndicator(parent)
        row.Add(self.spinner, 0, wx.ALIGN_CENTER_VERTICAL | wx.LEFT, 6)
        self.cancel = wx.Button(parent, label="Cancel")
        self.cancel.Bind(wx.EVT_BUTTON, lambda _e: self.guarded(lambda: self.press("cancel")))
        ax(self.cancel, "pcbc.run.cancel", "Cancel")
        row.Add(self.cancel, 0, wx.LEFT, 6)
        s.Add(row, 0, wx.EXPAND)
        # The counts and the done line, which wraps to a third line in a narrow window (its changes since the last
        # Check), so E keeps three lines for them.
        self.run_counts = readonly(parent, 3)
        s.Add(self.run_counts, 0, wx.EXPAND | wx.TOP, 2)
        self.notice = readonly(parent, 2)
        self.notice.SetForegroundColour(colour("red"))
        s.Add(self.notice, 0, wx.EXPAND | wx.TOP, 2)
        for w in (self.gauge, self.spinner, self.cancel):
            w.Hide()
        return s

    # Every handler runs guarded: a stop is said in E's notice line, in Activity and in the log.

    def said_in(self, ctrl, text):
        """A refusal under a form in the detail pane, shown only while it has words, so an empty one takes no room
        there. (E's notice keeps its height: the rows never change height when a stop is said, §37.15.)"""
        ctrl.ChangeValue(text)
        if ctrl.IsShown() != bool(text):
            ctrl.Show(bool(text))
            self.relayout()

    def say(self, text):
        self.notice.ChangeValue(text)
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
        self.say(said + (" (traceback in the log)" if trace else ""))

    def press(self, action, rid=None, **fields):
        """A button: one request through the session's dispatcher, as the owner's."""
        rid = rid or self.s.owner_id()
        self.s.dispatch({"action": action, "id": rid, **fields})
        return rid

    def awaited(self):
        """The id of a write the form waits on, taken before the press: its answer may come back before `press`
        returns."""
        self.pending = self.s.owner_id()
        return self.pending

    # Drawing: the document, posted by the session.

    def post(self, doc, move=None):
        """The session's way in, from any thread."""
        wx.CallAfter(self.render, doc, move)

    def render(self, doc, move=None):
        if self.ended:
            return
        self.doc = doc
        self.received = time.monotonic()
        self.scope_text.SetLabel(doc["scope"]["text"])
        busy = doc["busy"]
        self.buttons["whole"].Enable(not shim.whole_file(doc["scope"]))
        for k in ("check", "sync"):
            self.buttons[k].Enable(busy is None)
        self.draw_attention(doc["attention"])
        self.draw_tree()
        self.draw_findings()
        self.draw_activity()
        c = doc["counts"]
        self.book.SetPageText(1, f"Findings {c['errors']} E · {c['warnings']} W")
        self.draw_run()
        q = doc["question"]
        if q and q != self.question_seen:
            self.question_seen = q
            if q["kind"] == "sync":
                self.show_page("sync")
            elif q["kind"] == "remove":
                move = {"tab": "requirements", "selected": q["key"]}
        elif not q:
            self.question_seen = None
        if move:
            self.apply_move(move)
        else:
            self.refresh_page()
        self.panel.Layout()

    def draw_attention(self, items):
        if items == self.attention:
            return
        self.attention = items
        self.attention_box.Clear(True)
        for i, a in enumerate(items):
            line = wx.BoxSizer(wx.HORIZONTAL)
            t = wx.StaticText(self.panel, label=a["text"])
            ax(t, f"pcbc.attention.{i}", a["text"])
            line.Add(t, 1, wx.ALIGN_CENTER_VERTICAL | wx.RIGHT, 8)
            if a["action"]:
                b = wx.Button(self.panel, label=ACTION_BUTTONS[a["action"]])
                b.Bind(wx.EVT_BUTTON, lambda _e, k=a["action"]: self.guarded(lambda: self.on_attention(k)))
                ax(b, f"pcbc.attention.{i}.action", ACTION_BUTTONS[a["action"]])
                line.Add(b, 0)
            self.attention_box.Add(line, 0, wx.EXPAND | wx.BOTTOM, 2)
        self.panel.Layout()

    def tree_filter(self):
        return FILTER_CHOICES[self.filter.GetSelection()][0]

    def draw_tree(self):
        """The tree made the document's in place (§3: selection, expansion and scroll kept): a statement seen for the
        first time opens; every row the owner left open is open again after rows under it come and go, which the native
        outline can close."""
        nodes = shim.tree_nodes(self.doc, self.tree_filter(), set(self.doc.get("changed") or []))
        added = self.model.update(nodes)
        for k in added:
            node = self.model.nodes[k]
            if node["kind"] == "statement" and k not in self.seen:
                self.opened.add(k)
            self.seen.add(k)
        for k in list(self.opened):
            if k in self.model.nodes and self.model.kids.get(k) and not self.tree.IsExpanded(self.model.item(k)):
                self.tree.Expand(self.model.item(k))
        if self.selected and self.selected in self.model.nodes and self.tree.GetSelection() != self.model.item(self.selected):
            if self.book.GetSelection() == 0 and self.page not in ("add", "sync", "errors"):
                self.tree.Select(self.model.item(self.selected))

    def visible_findings(self):
        want = FROM_CHOICES[self.finding_from.GetSelection()]
        return [f for f in self.doc["findings"] if want == "All" or f["from"] == want]

    def draw_findings(self, force=False):
        rows = self.visible_findings()
        cells = [[f["severity"], f["from"], f["code"] or "", f["subject"] or f.get("physics") or "", f.get("measure") or "", f["text"], f.get("place") or ""] for f in rows]
        sig = [(f["key"], *c) for f, c in zip(rows, cells)]
        record = self.doc.get("record")
        self.findings_head.SetLabel(f"From the Check record of {record['at']}" if record else "No Check record yet")
        if sig == self.finding_sig and not force:
            return
        self.finding_sig = sig
        keep = self.selected if self.selected in {f["key"] for f in rows} else None
        self.findings.DeleteAllItems()
        self.finding_rows = rows
        for c in cells:
            self.findings.AppendItem(c)
        if keep:
            self.findings.SelectRow([f["key"] for f in rows].index(keep))

    def draw_activity(self):
        rows = self.doc["activity"]
        if len(rows) < self.activity_shown:
            self.activity.DeleteAllItems()
            self.activity_shown = 0
        for a in rows[self.activity_shown:]:
            self.activity.AppendItem([a["at"], a["by"], a["action"], a["result"], a.get("took") or ""])
        if len(rows) > self.activity_shown and self.activity.GetItemCount():
            self.activity.EnsureVisible(self.activity.RowToItem(self.activity.GetItemCount() - 1))
        self.activity_shown = len(rows)

    def draw_run(self):
        """E: the record behind the verdicts and the counts; while an action runs, its step, its time and the step's
        time in the run before, a gauge by whole steps and a spinner, Cancel, and what is queued."""
        doc = self.doc
        busy = doc["busy"]
        last = doc.get("last") or {}
        if busy:
            label = {"check": "Check", "sync": "Sync rules", "apply": "Sync rules · Apply"}.get(busy["action"], busy["action"])
            elapsed = (busy.get("elapsed_ms") or 0) / 1e3 + (time.monotonic() - self.received)
            before = f"last run {busy['last_ms'] / 1e3:.1f} s" if busy.get("last_ms") else "no earlier run"
            self.run_line.ChangeValue(f"{label} · step {busy['step']} of {busy['of']}: {busy['name']} · {elapsed:.1f} s ({before})")
            self.gauge.SetRange(max(busy["of"], 1))
            self.gauge.SetValue(max(busy["step"] - 1, 0))
            for w in (self.gauge, self.spinner, self.cancel):
                w.Show()
            self.spinner.Start()
            self.cancel.Enable(bool(busy.get("cancellable")))
            queued = "; ".join(f"queued: {q['action'].capitalize()} ({q['why']})" for q in doc.get("queued") or [])
            self.run_counts.ChangeValue((queued + " · " if queued else "") + "the previous verdicts stay until it lands")
        else:
            self.spinner.Stop()
            for w in (self.gauge, self.spinner, self.cancel):
                w.Hide()
            self.run_line.ChangeValue(shim.record_line(doc.get("record")))
            text = shim.counts_line(doc["counts"], doc.get("record") is not None)
            if last.get("action") == "check" and last.get("ok") is not None and last.get("timing_ms"):
                t = last["timing_ms"]
                parts = shim.timing_text(t)
                text += f"\ndone {last['ended']} in {t.get('total', 0) / 1e3:.1f} s" + (f" ({parts})" if parts else "")
                if last.get("changes"):
                    text += " · since the previous Check: " + "; ".join(c["text"] for c in last["changes"])
            elif last.get("said") and last.get("action") in ("check", "sync"):
                text += f"\n{last['action']}: {last['said']}"
            self.run_counts.ChangeValue(text)
        self.run_line.GetParent().Layout()

    # The selection, and the detail it shows.

    def apply_move(self, move):
        """A tab and row a request (or a Physics window press) selects: the window follows, as the owner would; a press
        in KiCad brings it to the front."""
        if move.get("raise"):
            bring_to_front(self)
        if "tab" not in move:
            self.refresh_page()
            return
        tab = move.get("tab") or "requirements"
        self.book.ChangeSelection(TABS.index(tab))
        key = move.get("selected")
        if key and tab == "requirements" and key in self.model.nodes:
            item = self.model.item(key)
            self.tree.Select(item)
            self.tree.EnsureVisible(item)
        if key and tab == "findings":
            keys = [f["key"] for f in self.finding_rows]
            if key in keys:
                self.findings.SelectRow(keys.index(key))
        self.selected = key
        self.show_selected(key)

    def on_tab(self, event):
        event.Skip()
        self.s.set_ui(tab=TABS[event.GetSelection()])

    def on_filter(self):
        self.s.set_ui(filter=self.tree_filter())
        self.draw_tree()

    def on_tree_select(self):
        item = self.tree.GetSelection()
        key = self.model.key(item) if item else None
        if key is None:
            return
        self.selected = key
        self.show_selected(key)

    def on_finding_select(self):
        row = self.findings.GetSelectedRow()
        if row < 0:
            return
        self.selected = self.finding_rows[row]["key"]
        self.show_selected(self.selected)

    def show_page(self, name):
        self.page = name
        self.pages.ChangeSelection(self.page_index[name])
        self.s.set_ui(page=name, selected=self.selected)
        self.on_detail_size(None)

    def show_selected(self, key):
        """The page of the selection's kind, filled from the document."""
        if key is None:
            self.show_page("empty")
            return
        kind, entry, statement = shim.find(self.doc, key)
        if kind is None and key.endswith(shim.ABSENT_GROUP):
            stmt = shim.find(self.doc, key[: -len(shim.ABSENT_GROUP)])[1]
            names = [i["name"] for i in stmt["inputs"] if i["state"] == "absent"] if stmt else []
            self.text_head.SetLabel(f"{len(names)} inputs not stated: open one to state it")
            self.text_body.ChangeValue("\n".join(names))
            self.show_page("text")
            return
        if kind is None:
            self.show_page("empty")
            return
        getattr(self, f"fill_{kind}")(entry, statement)

    def refresh_page(self):
        """The page shown, drawn again from a new document; an Input form the owner typed in keeps his text."""
        if self.page in ("check", "input", "statement", "finding", "text") and self.selected:
            self.show_selected(self.selected)
        elif self.page == "sync":
            q = self.doc.get("question")
            if q and q["kind"] == "sync":
                self.fill_sync(q)
            else:
                # A newer Sync with nothing to push took the review's place.
                self.back_to_row()
        elif self.page == "add":
            self.check_add_result()

    def fill_fact(self, f, r):
        self.text_head.SetLabel(f"{r['subject']} · {f['code']} ({f['severity']})")
        self.text_body.ChangeValue(f"{f['message']}\n\nat {f['at'] or r['at']}")
        self.show_page("text")

    def fill_check(self, c, r):
        self.check_head.SetLabel(f"{r['subject']} · {c['property']}")
        self.check_word.SetLabel(f"{c['word']} · by {c['by_text']}" + ("  (changed by the last Check)" if c["key"] in (self.doc.get("changed") or []) else ""))
        self.check_limits.SetLabel(f"required {c['required'] or '(no limit stated)'} · measured {c['measured_text'] or 'nothing'}")
        self.check_word.SetForegroundColour(colour(c["look"]["colour"]) or wx.NullColour)
        self.check_reason.ChangeValue(c["reason"])
        lines = []
        if c.get("checker"):
            lines.append(f"checker: {c['checker']}")
        for m in c.get("evidence") or []:
            measured = shim._quantity(m.get("measured")) or "nothing measured"
            limit = shim._quantity(m.get("limit"))
            lines.append(f"{m.get('name')}: {measured}" + (f" against {limit} ({m.get('keep', '').replace('_', ' ')})" if limit else ""))
        for k in c.get("findings") or []:
            f = shim.find(self.doc, k)[1]
            if f:
                lines.append(f"finding {k}: {f['text']}")
        lines.append(shim.stated_at(r))
        self.check_more.ChangeValue("\n".join(lines))
        self.show_page("check")

    def fill_statement(self, r, _r=None):
        self.st_head.SetLabel(r["subject"])
        self.st_rollup.SetLabel(r["rollup"])
        self.st_lock.SetLabel(shim.stated_at(r) + (f"; read-only: {r['read_only']}" if r["read_only"] else ""))
        body = shim.part_lines(r["names"]["parts"], self.doc["parts"])
        if r.get("note"):
            body.append(f"pcbc: {r['note']}")
        if r.get("source"):
            body.append(f"source: {r['source']}")
        body.extend(f"{f['code']} ({f['severity']}): {f['message']}" for f in r["facts"])
        self.st_body.ChangeValue("\n".join(body))
        q = self.doc.get("question")
        asked = q if q and q["kind"] == "remove" and q["key"] == r["key"] else None
        confirming = asked or (self.page == "statement" and getattr(self, "st_confirm_key", None) == r["key"])
        self.st_confirm.SetLabel(("A request asks: " if asked else "") + shim.remove_text(r) if confirming else "")
        for w in (self.st_yes, self.st_no):
            w.Show(bool(confirming))
        self.st_ask.Enable(r["editable"] and not confirming)
        self.show_page("statement")

    def fill_finding(self, f, _r=None):
        self.fi_head.SetLabel(f"{f['severity']} · {f['from']} · {f['code'] or ''}")
        lines = [f["text"], ""]
        if f.get("measure"):
            lines.append(f"measured: {f['measure']}")
        if f.get("req"):
            lines.append(f"requirement: {f['subject']}")
            lines.append(shim.stated_at({"key": f["req"], "at": f.get("physics")}))
        elif f.get("physics"):
            lines.append(f"at {f['physics']}")
        if f.get("place"):
            lines.append(f"place: {f['place']}")
        self.fi_body.ChangeValue("\n".join(lines))
        self.show_page("finding")

    # The Input page: the Set form (§3).

    def fill_input(self, i, r):
        """The Set form bound to a field: rebound clean on a new document; with the owner's text in it, the text kept
        and, when the physics file changed since the edit began, said."""
        closure = self.doc.get("closure")
        if self.bound and self.bound["key"] == i["key"] and self.bound["dirty"]:
            self.bound["entry"] = i
            changed = closure != self.bound["closure"]
            self.in_conflict.SetLabel(f"the physics file changed since this edit began ({(self.bound['closure'] or '')[:4]}… → {(closure or '')[:4]}…): Set will be refused as edit.conflict" if changed else "")
            self.in_again.Show(changed)
            self.check_set_result()
            self.show_page("input")
            return
        self.bound = {"key": i["key"], "closure": closure, "entry": i, "dirty": False, "statement": r["key"]}
        self.in_head.SetLabel(f"{r['subject']} · {i['name']}   {i['word']}")
        chip = {"set": f"set · cited by {i['by']}", "owed": f"owes {(i['owes'] or {}).get('fact')} ({(i['owes'] or {}).get('severity')})", "gap": "GAP: spec.gap (error)", "absent": "not stated: Set adds it"}[i["state"]]
        self.in_chip.SetLabel(chip)
        self.in_doc.SetLabel(i["doc"])
        self.in_type.SetLabel(i["type"])
        self.in_lock.SetLabel(f"read-only: {i['read_only']}" if not i["editable"] else "")
        choices = shim.value_choices(i["schema"])
        lines = shim.multiline(i["schema"])
        self.in_choice.Show(bool(choices))
        self.in_lines.Show(not choices and lines)
        self.in_value.Show(not choices and not lines)
        text = i["text"] if i["state"] == "set" and i["text"] is not None else ""
        if choices:
            self.in_choice.Set(choices)
            self.in_choice.SetSelection(choices.index(text) if text in choices else wx.NOT_FOUND)
        self.in_value.ChangeValue(text)
        self.in_lines.ChangeValue(text)
        self.in_unit.SetLabel(i["unit"] or "")
        self.in_source.ChangeValue("")
        self.in_required.SetLabel("required: the value is a number" if i["cite_required"] else "")
        src = i["source"]
        self.in_now.SetLabel(f"Source now ({src['from']}): {src['text']}" if src.get("text") else "")
        self.in_use.Show(bool(src.get("text")))
        self.in_conflict.SetLabel("")
        self.in_again.Hide()
        self.said_in(self.in_refused, "")
        self.in_gap.Show(i["gap_allowed"])
        self.in_remove.Show(i["state"] != "absent")
        for w in (self.in_value, self.in_lines, self.in_choice, self.in_source, self.in_set, self.in_gap, self.in_remove, self.in_use):
            w.Enable(i["editable"])
        self.enable_set()
        self.show_page("input")

    def form_value(self):
        if self.in_choice.IsShown():
            at = self.in_choice.GetSelection()
            return self.in_choice.GetString(at) if at != wx.NOT_FOUND else ""
        return (self.in_lines if self.in_lines.IsShown() else self.in_value).GetValue()

    def enable_set(self):
        i = self.bound and self.bound["entry"]
        if not i:
            return
        self.in_set.Enable(i["editable"] and (not i["cite_required"] or bool(self.in_source.GetValue().strip())))

    def on_form_edit(self, event):
        event.Skip()
        if self.bound:
            self.bound["dirty"] = True
        self.enable_set()

    def on_form_key(self, event):
        key = event.GetKeyCode()
        if key in (wx.WXK_RETURN, wx.WXK_NUMPAD_ENTER) and event.CmdDown():
            self.guarded(self.on_set)
        elif key == wx.WXK_ESCAPE:
            self.guarded(self.on_revert)
        else:
            event.Skip()

    def on_use_source(self):
        """The source now copied into Source: the owner's deliberate act, never done for him (§34.3.4)."""
        src = self.bound["entry"]["source"]
        self.in_source.SetValue(src.get("text") or "")

    def on_revert(self):
        if self.bound:
            self.bound["dirty"] = False
            self.show_selected(self.bound["key"])

    def on_set(self, value=None):
        if not self.bound:
            raise shim.Stop("select a field first")
        i = self.bound["entry"]
        if not i["editable"]:
            raise shim.Stop(f"{i['key']} is read-only: {i['read_only']}")
        value = self.form_value() if value is None else value
        cite = "" if value in ("GAP", "-") else self.in_source.GetValue()
        self.said_in(self.in_refused, "")
        self.press("set", rid=self.awaited(), key=i["key"], value=value, cite=cite, expect=self.bound["closure"])

    def check_set_result(self):
        last = self.doc.get("last") or {}
        if self.pending and last.get("request") == self.pending:
            self.pending = None
            if last["ok"]:
                self.bound["dirty"] = False
                self.show_selected(self.bound["key"])
            else:
                self.said_in(self.in_refused, "\n".join(last.get("facts") or [last.get("said") or "refused"]))

    # The Statement page: Jump and the inline Remove confirm.

    def on_remove_ask(self):
        kind, r, _ = shim.find(self.doc, self.selected)
        if kind != "statement":
            raise shim.Stop("select a statement to remove it")
        self.st_confirm_key = r["key"]
        self.st_expect = self.doc.get("closure")
        self.fill_statement(r)

    def on_remove_answer(self, yes):
        q = self.doc.get("question")
        key = self.selected
        self.st_confirm_key = None
        if q and q["kind"] == "remove" and q["key"] == key:
            self.press("answer", kind="remove", yes=yes)
        elif yes:
            self.press("remove", key=key, expect=getattr(self, "st_expect", None) or self.doc.get("closure"))
        self.show_selected(key)

    # The Add page (§3).

    def on_add(self):
        if not self.s.lang:
            raise shim.Stop("pcbc's language is not read yet: no statement to add")
        self.add_expect = self.doc.get("closure") if self.doc else None
        if not self.add_expect:
            raise shim.Stop("the physics file's rows are not read: nothing to write against")
        kinds = shim.statements(self.s.lang)
        offers = [(o["statement"], o["positionals"]) for o in self.doc["offers"]]
        self.add_offers = offers + [(k, []) for k in sorted(kinds) if k not in {o[0] for o in offers}]
        self.add_kind.Set([f"{k}({', '.join(p)})" if p else k for k, p in self.add_offers])
        self.add_kind.SetSelection(0)
        self.add_source.ChangeValue("")
        self.said_in(self.add_refused, "")
        self.on_add_kind()
        self.show_page("add")

    def on_add_kind(self):
        kind, positionals = self.add_offers[self.add_kind.GetSelection()]
        d = shim.statements(self.s.lang)[kind]
        names = [p["name"] for p in d.get("positional", [])] + ([f"{d['variadic']['name']}…"] if d.get("variadic") else [])
        self.add_doc.SetLabel(f"{d['doc']}\nIn order: {', '.join(names) or 'none'}.")
        self.add_stations.Set(positionals)
        self.add_grid.Clear(True)
        named = [f for f in d.get("named", []) if f["name"] != "source"]
        named.sort(key=lambda f: (not f.get("required"), not f.get("absent")))
        self.add_fields = []
        for f in named:
            mark = " *" if f.get("required") else (" (owes " + f["absent"]["fact"] + ")" if f.get("absent") else "")
            self.add_grid.Add(wx.StaticText(self.add_page, label=f"{f['name']}{mark}"), 0, wx.ALIGN_CENTER_VERTICAL)
            t = wx.TextCtrl(self.add_page)
            t.SetToolTip(f"{f.get('type', '')}: {f.get('doc', '')}")
            self.add_grid.Add(t, 1, wx.EXPAND)
            self.add_grid.Add(wx.StaticText(self.add_page, label=(f.get("schema") or {}).get("unit") or ""), 0, wx.ALIGN_CENTER_VERTICAL)
            self.add_fields.append((f["name"], t))
        self.on_detail_size(None)

    def on_station_move(self, step):
        at = self.add_stations.GetSelection()
        items = list(self.add_stations.GetItems())
        to = at + step
        if at < 0 or not 0 <= to < len(items):
            return
        items[at], items[to] = items[to], items[at]
        self.add_stations.Set(items)
        self.add_stations.SetSelection(to)

    def on_station_delete(self):
        at = self.add_stations.GetSelection()
        if at >= 0:
            self.add_stations.Delete(at)

    def on_station_append(self):
        if self.add_entry.GetValue().strip():
            self.add_stations.Append(self.add_entry.GetValue().strip())
            self.add_entry.ChangeValue("")

    def on_add_send(self):
        kind = self.add_offers[self.add_kind.GetSelection()][0]
        fields = [(name, t.GetValue()) for name, t in self.add_fields if t.GetValue().strip()]
        self.said_in(self.add_refused, "")
        self.press("add", rid=self.awaited(), statement=kind, positionals=list(self.add_stations.GetItems()), fields=fields, source=self.add_source.GetValue(), expect=self.add_expect)

    def check_add_result(self):
        last = self.doc.get("last") or {}
        if self.pending and last.get("request") == self.pending:
            self.pending = None
            if last["ok"]:
                self.pick_toggle.SetValue(False)
                self.pick_timer.Stop()
                self.show_page("empty")
            else:
                self.said_in(self.add_refused, "\n".join(last.get("facts") or [last.get("said") or "refused"]))

    def on_add_cancel(self):
        self.pick_toggle.SetValue(False)
        self.on_pick()
        self.back_to_row()

    def back_to_row(self):
        """The detail of the row the tree still shows selected, after a page of no row (Add, Sync's review) is left; the
        empty page when none is. (The GUI re-check of 00d2c21: Sync's answer left "Select a row" beside a row still
        selected, and clicking that row again brought nothing back, as its selection did not change.)"""
        self.show_selected(self.selected)

    def on_pick(self):
        """Pick pads in order on or off. Its instruction is a plain line under the button while it picks, gone when it
        stops (the GUI pass of f2e1661: it was E's red notice, the error line, and stayed after picking stopped)."""
        if self.pick_toggle.GetValue():
            self.order = []
            self.pick_timer.Start(int(sessions.PICK_S * 1000))
            self.add_pick_hint.SetLabel(PICK_HINT)
        else:
            self.pick_timer.Stop()
            self.add_pick_hint.SetLabel("")
        self.relayout()

    def on_pick_poll(self):
        self.s.pick(self.order, lambda order, nets, refused: wx.CallAfter(self.picked, order, nets, refused))

    def picked(self, order, nets, refused):
        if refused:
            self.say(refused)
            return
        new = [f"{r}:{n}" for r, n in order[len(self.order):]]
        self.order = order
        if not new:
            return
        kind = self.add_offers[self.add_kind.GetSelection()][0] if self.page == "add" else None
        if kind == "Path" and not self.add_stations.GetItems() and nets.get(new[0]):
            self.add_stations.Append(nets[new[0]])
        for p in new:
            self.add_stations.Append(p)

    # The Sync review page.

    def fill_sync(self, q):
        """The list, and below it in a line of its own what Apply cannot take back, naming the project's file (§37.19);
        a new warning is wrapped anew, since the page was laid out before it was filled."""
        warning = q.get("warning", "")
        self.sy_list.ChangeValue("\n".join([line for line in q["lines"] if line != warning] + q.get("notes", [])))
        if self.wrapped.get(id(self.sy_warning), (self.sy_warning.GetLabel(),))[0] != warning:
            self.sy_warning.SetLabel(warning)
            self.relayout()

    def on_sync_answer(self, yes):
        self.press("answer", kind="sync", yes=yes)
        self.back_to_row()

    # Attention actions and the rest of the bar.

    def on_attention(self, action):
        if action in ("check", "sync", "accept", "init", "routed"):
            self.press(action)
        elif action == "errors":
            errors = self.doc.get("file_errors") or []
            self.er_head.SetLabel(f"The physics file has {len(errors)} error(s) no row shows:")
            self.er_body.ChangeValue("\n".join(errors))
            self.show_page("errors")
        elif action == "review":
            if self.doc["question"]["kind"] == "sync":
                self.show_page("sync")
                self.refresh_page()
            else:
                self.press("review")
        elif action == "locate":
            wx.CallAfter(self.on_locate)

    def on_whole(self):
        self.press("window", editor=self.doc["editor"] if self.doc else "pcb", scope=shim.empty_scope())

    def on_tree_activate(self):
        kind = shim.find(self.doc, self.selected)[0] if self.selected else None
        if kind == "input":
            self.focus_value()
        elif kind in ("statement", "check", "fact"):
            self.on_jump()

    def on_tree_key(self, event):
        """Return or typing on a field's row focuses Value (§3 Opening a field), typing with its first character."""
        kind = shim.find(self.doc, self.selected)[0] if self.doc and self.selected else None
        code = event.GetUnicodeKey()
        if kind == "input" and self.page == "input" and not (event.CmdDown() or event.ControlDown()) and code != wx.WXK_NONE and code >= 32 and chr(code).isprintable():
            self.focus_value()
            target = self.in_lines if self.in_lines.IsShown() else self.in_value
            if target.IsShown() and target.IsEnabled():
                target.AppendText(chr(code) if event.ShiftDown() else chr(code).lower())
            return
        if kind == "input" and event.GetKeyCode() in (wx.WXK_RETURN, wx.WXK_NUMPAD_ENTER):
            self.focus_value()
            return
        event.Skip()

    def focus_value(self):
        for c in (self.in_choice, self.in_lines, self.in_value):
            if c.IsShown() and c.IsEnabled():
                c.SetFocus()
                return

    def on_jump(self):
        if self.book.GetSelection() == 1:
            row = self.findings.GetSelectedRow()
            if row < 0:
                raise shim.Stop("select a finding first")
            self.press("jump", key=self.finding_rows[row]["key"])
            return
        if not self.selected:
            raise shim.Stop("select a row first")
        self.press("jump", key=self.selected)

    def on_locate(self):
        """Locate pcbc: the native file dialog, the one modal left, opened through CallAfter so the press returns."""
        with wx.FileDialog(self, "Locate pcbc", style=wx.FD_OPEN | wx.FD_FILE_MUST_EXIST) as d:
            if d.ShowModal() != wx.ID_OK:
                return
            chosen = d.GetPath()
        self.s.locate(chosen)

    def on_detail_size(self, event):
        if event is not None:
            event.Skip()
        self.relayout()

    def relayout(self):
        """The detail pane laid out again after its size, its page, or what its page shows changed. The GUI pass of
        f2e1661 (2026-11-30) saw rows a page added or showed keep their first place until something else laid the frame
        out: Path's fields stacked at the top, Remove and Keep over the title, a field's words over its value. Each
        wrapped label is wrapped anew from its own words (wx writes the breaks into the label, so a label first wrapped
        narrow stayed narrow); the page shown is laid out by its own sizer, which the pane's layout does not reach
        while the page's size is unchanged; the pane's scrolled size fits the page. Its width is the page shown's: a
        book's best width is its widest page's, so a hidden page wider than the pane, such as an Add form left filled,
        would widen the page shown."""
        width = self.detail.GetClientSize().width - 32
        if width > 40:
            for t in self.wraps:
                label = t.GetLabel()
                raw, was = self.wrapped.get(id(t), (None, None))
                raw = raw if label == was else label
                t.SetLabel(raw)
                t.Wrap(width)
                self.wrapped[id(t)] = (raw, t.GetLabel())
        page = self.pages.GetCurrentPage()
        if page is not None:
            page.InvalidateBestSize()
            self.pages.SetMinSize((page.GetBestSize().width, -1))
        self.pages.InvalidateBestSize()
        self.detail.FitInside()
        self.detail.Layout()
        if page is not None:
            page.Layout()

    # Polling: its KiCad, requests, and the files the rows read (§34.3.1, §34.3.3), all by the session.

    def on_poll(self):
        """A poll: the session's tick, the run strip's clock, and the window's end once its KiCad is gone."""
        try:
            self.s.tick()
        except sessions.Gone:
            self.end(self.s.gone)
            return
        if self.doc and self.doc["busy"]:
            self.draw_run()

    def end(self, why):
        """The window's KiCad is gone (§34.3.1): said once, the lock freed at once, so the next press of an action
        becomes a new window, and the window closed, which ends its process. Locate's file dialog, if open, is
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
        self.s.stop()
        event.Skip()


def message(text):
    """A stop before the window exists, shown on its own."""
    wx.App(False)
    wx.MessageBox(text, "pcbc", wx.OK | wx.ICON_INFORMATION)


def run(s, lock, request):
    """The window: made and shown at once at the front, its engine started, its first request dispatched (the run strip
    shows it running), polled and its KiCad watched until the owner closes it or that KiCad is gone (§34.3.1,
    `s.gone` then says why)."""
    app = wx.App(False)
    w = PhysicsWindow(s, lock)
    bring_to_front(w)
    s.start(w.post)
    w.render(s.document())
    w.timer.Start(int(sessions.POLL_S * 1000))
    s.dispatch(request)
    app.MainLoop()
