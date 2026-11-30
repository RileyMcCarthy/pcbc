# SPDX-License-Identifier: GPL-3.0-or-later
"""Every KiCad API call the plugin makes, and nothing else (docs/rust-architecture.md §34.7.5). Each takes a
`kiapi.client.Client`, sends one command (the DRC task's polling aside) and returns plain values, the API's JSON
field names kept; a refusal is the client's `Refused`. No call commits, injects a marker or saves a file (§34.6).

On the pin, `validateProject` refuses the project that is open (§34.1), so the net-class calls go out with its
workaround: an empty project for the classes, a project of another name for the assignments. A re-pin that fixes it
changes only this file."""
import time

from google.protobuf import descriptor_pool, json_format, message_factory

from kiapi.client import PB

_base = PB["common.commands.base_commands_pb2"]
_editor = PB["common.commands.editor_commands_pb2"]
_project = PB["common.commands.project_commands_pb2"]
_probe = PB["common.commands.cross_probe_commands_pb2"]
_types = PB["common.types.base_types_pb2"]
_tasks = PB["common.tasks_pb2"]
_board = PB["board.board_commands_pb2"]
_board_tasks = PB["board.board_tasks_pb2"]
_rules = PB["board.board_rules_pb2"]
_board_types = PB["board.board_types_pb2"]
_settings = PB["common.types.project_settings_pb2"]
_enums = PB["common.types.enums_pb2"]
_sch = PB["schematic.schematic_commands_pb2"]

# How often the DRC task's status is asked, and how long the plugin waits for the task: owner preferences (§37.3),
# headroom over the task §34.15 measured, done at the first poll in 0.04-0.07 s on buck.
POLL_S = 0.05
TASK_LIMIT_S = 300


def as_dict(message):
    return json_format.MessageToDict(message, preserving_proto_field_name=True)


def _items(anys):
    """Items packed as `Any`, each as `{type, item}`: its message name (`Track`, `Pad`, `SchematicSymbolInstance` …) and
    its JSON."""
    out = []
    for a in anys:
        name = a.type_url.split("/")[-1]
        m = message_factory.GetMessageClass(descriptor_pool.Default().FindMessageTypeByName(name))()
        a.Unpack(m)
        out.append({"type": name.rsplit(".", 1)[-1], "item": as_dict(m)})
    return out


def document(kind, board_filename=None, sheet_path=None, project=None):
    """A DocumentSpecifier: the board by its file name, or the schematic of `project` (a document's project as
    `GetOpenDocuments` gives it, which the schematic's calls require), at one sheet when `sheet_path` (KIID values)
    names one."""
    if kind == "pcb":
        return _types.DocumentSpecifier(type=_types.DOCTYPE_PCB, board_filename=board_filename)
    doc = _types.DocumentSpecifier(type=_types.DOCTYPE_SCHEMATIC)
    if project is not None:
        json_format.ParseDict(project, doc.project)
    if sheet_path is not None:
        doc.sheet_path.path.extend(_types.KIID(value=v) for v in sheet_path)
    return doc


def _board_doc(board_filename, project=None):
    doc = _types.DocumentSpecifier(type=_types.DOCTYPE_PCB, board_filename=board_filename)
    if project is not None:
        doc.project.CopyFrom(_types.ProjectSpecifier(name=project[1], path=project[0]))
    return doc


def open_documents(client, kind="pcb"):
    """`GetOpenDocuments` for the board (or the sheet): each document as a dict."""
    t = _types.DOCTYPE_PCB if kind == "pcb" else _types.DOCTYPE_SCHEMATIC
    return [as_dict(d) for d in client.call(_editor.GetOpenDocuments(type=t)).documents]


def ping(client):
    """`Ping`: whether KiCad's API answers, and whether it is the instance the client's token names (§34.3.1)."""
    client.call(_base.Ping())


def plugin_settings_path(client, identifier):
    return client.call(_base.GetPluginSettingsPath(identifier=identifier)).response


def kicad_binary_path(client, name):
    return client.call(_base.GetKiCadBinaryPath(binary_name=name)).path


def board_text(client, board_filename):
    """`SaveDocumentToString`: the live board, touching no file (§34.6 step 2)."""
    return client.call(_editor.SaveDocumentToString(document=_board_doc(board_filename))).contents


def modified(client, board_filename=None, doc=None):
    """`GetDocumentModifiedState` of the board (or of `doc`): its state's name."""
    doc = doc if doc is not None else _board_doc(board_filename)
    state = client.call(_editor.GetDocumentModifiedState(document=doc)).state
    return _editor.DocumentModifiedState.Name(state)


def selection(client, doc):
    """`GetSelection` in the editor `doc` names: each selected item as `{type, item}` (§34.3.2; not in pick order,
    §34.1)."""
    return _items(client.call(_editor.GetSelection(header=_types.ItemHeader(document=doc))).items)


def items_by_id(client, doc, kiids):
    """`GetItemsById`: each item as `{type, item}`."""
    r = client.call(_editor.GetItemsById(header=_types.ItemHeader(document=doc), items=[_types.KIID(value=k) for k in kiids]))
    return _items(r.items)


def items(client, doc, kinds):
    """`GetItems` of the given `KiCadObjectType` names (`KOT_PCB_PAD` …): each as `{type, item}`."""
    r = client.call(_editor.GetItems(header=_types.ItemHeader(document=doc), types=[_enums.KiCadObjectType.Value(k) for k in kinds]))
    return _items(r.items)


def items_by_net(client, board_filename, nets):
    """`GetItemsByNet`: the copper (pads, vias, tracks, zones) of the named nets, each as `{type, item}`."""
    r = client.call(_board.GetItemsByNet(header=_types.ItemHeader(document=_board_doc(board_filename)), nets=[_board_types.Net(name=n) for n in nets]))
    return _items(r.items)


def schematic_netlist(client, doc):
    """`GetSchematicNetlist`: KiCad's own nets of the open schematic, each with its items' KIIDs by sheet path."""
    return as_dict(client.call(_sch.GetSchematicNetlist(document=doc)))


def schematic_hierarchy(client, doc):
    """`GetSchematicHierarchy`: the schematic's sheets, each with its path."""
    return as_dict(client.call(_sch.GetSchematicHierarchy(document=doc)))


def run_drc(client, board_filename):
    """KiCad's DRC as a task (`StartDrcTask`, then `GetTaskStatus` until it ends, then `GetDrcTaskResult`): the result
    as a dict, or (state, message) when the task did not complete. The task deletes every marker on the board first, as
    the DRC dialog does, and keeps only the exclusions whose violation it reports again (§34.1)."""
    token = client.call(_board_tasks.StartDrcTask(board=_board_doc(board_filename))).token
    deadline = time.monotonic() + TASK_LIMIT_S
    while True:
        status = client.call(_tasks.GetTaskStatus(token=token))
        state = _tasks.TaskState.Name(status.state)
        if state != "TS_RUNNING":
            break
        if time.monotonic() > deadline:
            return state, f"still running after {TASK_LIMIT_S} s"
        time.sleep(POLL_S)
    if state != "TS_COMPLETED":
        return state, status.error_message
    return as_dict(client.call(_board_tasks.GetDrcTaskResult(token=token)))


def custom_rules(client, board_filename):
    """`GetCustomDesignRules`: KiCad's own parse of the rules file on disk, (status, error text)."""
    r = client.call(_board.GetCustomDesignRules(board=_board_doc(board_filename)))
    return _board.CustomRulesStatus.Name(r.status), r.error_text


def board_rules(client, board_filename):
    """`GetBoardDesignRules`: the board's rules as KiCad holds them now, as a dict."""
    return as_dict(client.call(_board.GetBoardDesignRules(board=_board_doc(board_filename))).rules)


def set_board_rules(client, board_filename, rules):
    """`SetBoardDesignRules` with the whole of `rules` (a dict as `board_rules` gives it)."""
    msg = json_format.ParseDict(rules, _rules.BoardDesignRules())
    client.call(_board.SetBoardDesignRules(board=_board_doc(board_filename), rules=msg))


def net_classes(client):
    """`GetNetClasses` (an empty project: the workaround)."""
    return [as_dict(c) for c in client.call(_project.GetNetClasses()).net_classes]


def merge_net_classes(client, classes):
    """`SetNetClasses` with `MMM_MERGE`: each class (name, priority, track width in nm) added or replaced by name, no
    other class touched."""
    msgs = []
    for c in classes:
        m = _settings.NetClass(name=c["name"], priority=c["priority"])
        m.board.track_width.value_nm = c["track_width_nm"]
        msgs.append(m)
    client.call(_project.SetNetClasses(net_classes=msgs, merge_mode=_types.MMM_MERGE))


def net_classes_for_nets(client, nets):
    """`GetNetClassForNets`: each named net's effective class as KiCad holds it now (the router's width among its
    fields), by net name; a net the board does not have is left out."""
    r = client.call(_board.GetNetClassForNets(net=[_board_types.Net(name=n) for n in nets]))
    return {name: as_dict(c) for name, c in r.classes.items()}


def _assignments_project(project):
    # validateProject on the pin refuses the open project's own name (§34.1); this name is not it.
    return _types.ProjectSpecifier(name=f"{project[1]} (pcbc)", path=project[0])


def net_class_assignments(client, project):
    """`GetNetClassAssignments`: the per-net assignments and the patterns, as dicts."""
    r = client.call(_project.GetNetClassAssignments(project=_assignments_project(project)))
    return as_dict(r)


def merge_patterns(client, project, patterns):
    """`SetNetClassAssignments` with `MMM_MERGE`: each pattern (text, class) added or re-pointed by its text, a class of
    "" removing it; no other pattern or assignment touched."""
    msgs = [_settings.NetClassPatternAssignment(pattern=p["pattern"], netclass=p["netclass"]) for p in patterns]
    client.call(_project.SetNetClassAssignments(project=_assignments_project(project), merge_mode=_types.MMM_MERGE, pattern_assignments=msgs))


def focus(client, doc, uuids):
    """`FocusOnItems` in the editor `doc` names (a schematic's items all on the sheet it names): no commit, no undo
    step, no modified flag (§34.1)."""
    client.call(_editor.FocusOnItems(document=doc, items=[_types.KIID(value=u) for u in uuids]))


def highlight(client, nets):
    """`HighlightNets`: the named nets highlighted in both editors."""
    client.call(_probe.HighlightNets(net_name=list(nets)))


def open_document(client, path, kind="pcb"):
    """`OpenDocument` (kicad-cli api-server only)."""
    t = _types.DOCTYPE_PCB if kind == "pcb" else _types.DOCTYPE_SCHEMATIC
    return as_dict(client.call(_project.OpenDocument(type=t, path=path)).document)
