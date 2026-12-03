# -*- coding: utf-8 -*-
"""Zero-dependency in-process Qt semantic probe for dcc-cua.

Supports PySide (Qt4), PySide2 (Qt5), PySide6 (Qt6), and PyQt4/5/6 across
Python 2.7 and Python 3.7+ with zero third-party dependencies.

Transport: QtNetwork.QLocalServer (Windows Named Pipe / Unix Domain Socket),
so callbacks execute safely inside the Qt GUI event loop without cross-thread
deadlocks or QAccessible::setActive(true) stalls.
"""

from __future__ import print_function, unicode_literals

import json
import os
import sys
import time
import uuid

PROTOCOL_SCHEMA = "dcc-cua.qt-probe.v1"
MAX_NAME_CHARS = 256
MAX_SNAPSHOT_NODES = 500
MAX_TEXT_CHARS = 4096
MAX_LINE_BYTES = 1024 * 1024

_PY2 = sys.version_info[0] == 2
if _PY2:
    _TEXT_TYPE = unicode  # noqa: F821
else:
    _TEXT_TYPE = str


def _to_text(value, limit=MAX_NAME_CHARS):
    if value is None:
        return ""
    if isinstance(value, bytes):
        try:
            text = value.decode("utf-8", "replace")
        except Exception:
            text = _TEXT_TYPE(value)
    else:
        text = _TEXT_TYPE(value)
    text = " ".join(text.split())
    if limit is not None and len(text) > limit:
        return text[:limit]
    return text


def _load_qt_binding():
    """Prefer the Qt binding already imported by the host DCC process."""
    candidates = ("PySide6", "PySide2", "PySide", "PyQt6", "PyQt5", "PyQt4")
    ordered = [name for name in candidates if name in sys.modules]
    ordered.extend([name for name in candidates if name not in ordered])

    last_error = None
    for name in ordered:
        try:
            root = __import__(name)
            QtCore = __import__(name + ".QtCore", fromlist=["QtCore"])
            QtGui = __import__(name + ".QtGui", fromlist=["QtGui"])
            QtNetwork = __import__(name + ".QtNetwork", fromlist=["QtNetwork"])
            try:
                QtWidgets = __import__(name + ".QtWidgets", fromlist=["QtWidgets"])
            except ImportError:
                # Qt4 (PySide / PyQt4) keeps widgets inside QtGui.
                QtWidgets = QtGui
            QtQuick = None
            QtQuickWidgets = None
            try:
                QtQuick = __import__(name + ".QtQuick", fromlist=["QtQuick"])
            except Exception:
                pass
            try:
                QtQuickWidgets = __import__(name + ".QtQuickWidgets", fromlist=["QtQuickWidgets"])
            except Exception:
                pass

            is_valid = _resolve_liveness_checker(name)
            qt_version = ""
            if hasattr(QtCore, "qVersion"):
                qt_version = _to_text(QtCore.qVersion(), 64)
            elif hasattr(QtCore, "__version__"):
                qt_version = _to_text(QtCore.__version__, 64)

            return {
                "name": name,
                "root": root,
                "QtCore": QtCore,
                "QtGui": QtGui,
                "QtWidgets": QtWidgets,
                "QtNetwork": QtNetwork,
                "QtQuick": QtQuick,
                "QtQuickWidgets": QtQuickWidgets,
                "is_valid": is_valid,
                "qt_version": qt_version,
            }
        except Exception as exc:
            last_error = exc
    raise RuntimeError("No supported Qt Python binding found: %s" % (last_error,))


def _resolve_liveness_checker(binding_name):
    shiboken_map = {
        "PySide6": "shiboken6",
        "PySide2": "shiboken2",
        "PySide": "shiboken",
    }
    mod_name = shiboken_map.get(binding_name)
    if mod_name:
        try:
            mod = __import__(mod_name)
            if hasattr(mod, "isValid"):
                return mod.isValid
        except Exception:
            pass
    if binding_name.startswith("PyQt"):
        for sip_name in (binding_name + ".sip", "sip"):
            try:
                sip_mod = __import__(sip_name, fromlist=["isdeleted"])
                if hasattr(sip_mod, "isdeleted"):
                    return lambda obj, _del=sip_mod.isdeleted: (obj is not None and not _del(obj))
            except Exception:
                pass
    return lambda obj: obj is not None


def _qt_enum(owner, group_name, member_name, default=None):
    """Compat helper for Qt4/Qt5 flat enums vs Qt6/PySide6 scoped enums."""
    group = getattr(owner, group_name, None)
    if group is not None and hasattr(group, member_name):
        return getattr(group, member_name)
    if hasattr(owner, member_name):
        return getattr(owner, member_name)
    return default


def _is_password_line_edit(qt, widget):
    QLineEdit = getattr(qt["QtWidgets"], "QLineEdit", None)
    if QLineEdit is None or not isinstance(widget, QLineEdit):
        return False
    echo = widget.echoMode()
    normal = _qt_enum(QLineEdit, "EchoMode", "Normal", 0)
    return echo != normal


def _widget_dpr(widget):
    if hasattr(widget, "devicePixelRatioF"):
        try:
            dpr = float(widget.devicePixelRatioF())
            if dpr > 0.0:
                return dpr
        except Exception:
            pass
    if hasattr(widget, "devicePixelRatio"):
        try:
            dpr = float(widget.devicePixelRatio())
            if dpr > 0.0:
                return dpr
        except Exception:
            pass
    return 1.0


def _widget_screen_rect(qt, widget):
    QPoint = qt["QtCore"].QPoint
    try:
        top_left = widget.mapToGlobal(QPoint(0, 0))
        width = int(widget.width())
        height = int(widget.height())
        if width <= 0 or height <= 0:
            return None
        dpr = _widget_dpr(widget)
        return {
            "x": int(round(top_left.x() * dpr)),
            "y": int(round(top_left.y() * dpr)),
            "width": int(round(width * dpr)),
            "height": int(round(height * dpr)),
            "dpr": round(dpr, 3),
        }
    except Exception:
        return None


def _widget_role_and_actions(qt, widget):
    W = qt["QtWidgets"]
    is_enabled = True
    try:
        is_enabled = bool(widget.isEnabled())
    except Exception:
        is_enabled = False

    def _inst(cls_name):
        cls = getattr(W, cls_name, None)
        return cls is not None and isinstance(widget, cls)

    if _inst("QCheckBox"):
        return "checkbox", (["click"] if is_enabled else [])
    if _inst("QRadioButton"):
        return "radio", (["click"] if is_enabled else [])
    if _inst("QAbstractButton"):
        return "button", (["click"] if is_enabled else [])
    if _inst("QLineEdit") or _inst("QTextEdit") or _inst("QPlainTextEdit"):
        return "textbox", (["type"] if is_enabled else [])
    if _inst("QComboBox"):
        actions = ["select_item", "click"] if is_enabled else []
        try:
            if is_enabled and widget.isEditable():
                actions.append("type")
        except Exception:
            pass
        return "combobox", actions
    if _inst("QAbstractSpinBox"):
        return "spinbutton", (["set_value", "type"] if is_enabled else [])
    if _inst("QAbstractSlider"):
        return "slider", (["set_value"] if is_enabled else [])
    if _inst("QTabBar"):
        return "tablist", (["select_item", "click"] if is_enabled else [])
    if _inst("QTreeView") or _inst("QTreeWidget"):
        return "tree", (["select_item", "click"] if is_enabled else [])
    if _inst("QListView") or _inst("QListWidget"):
        return "list", (["select_item", "click"] if is_enabled else [])
    if _inst("QTableView") or _inst("QTableWidget"):
        return "table", (["select_item", "click"] if is_enabled else [])
    if _inst("QMenu") or _inst("QMenuBar"):
        return "menu", (["click"] if is_enabled else [])
    return None, []


def _widget_name(qt, widget, sensitive):
    """Build bounded public semantic name without ever leaking sensitive values."""
    for getter in ("accessibleName", "windowTitle"):
        fn = getattr(widget, getter, None)
        if callable(fn):
            try:
                val = _to_text(fn())
                if val:
                    return val
            except Exception:
                pass
    W = qt["QtWidgets"]
    QAbstractButton = getattr(W, "QAbstractButton", None)
    if QAbstractButton is not None and isinstance(widget, QAbstractButton):
        try:
            val = _to_text(widget.text()).replace("&", "")
            if val:
                return val
        except Exception:
            pass
    if not sensitive:
        for getter in ("placeholderText", "toolTip", "statusTip"):
            fn = getattr(widget, getter, None)
            if callable(fn):
                try:
                    val = _to_text(fn())
                    if val:
                        return val
                except Exception:
                    pass
    try:
        obj_name = _to_text(widget.objectName())
        if obj_name:
            return obj_name
    except Exception:
        pass
    return _to_text(widget.metaObject().className())


def _qml_item_role_and_actions(item):
    class_name = _to_text(item.metaObject().className(), 64)
    lower = class_name.lower()
    enabled = True
    try:
        enabled = bool(item.isEnabled())
    except Exception:
        enabled = False

    if "button" in lower:
        return "button", (["click"] if enabled else [])
    if "checkbox" in lower:
        return "checkbox", (["click"] if enabled else [])
    if "textfield" in lower or "textinput" in lower or "textarea" in lower:
        return "textbox", (["type"] if enabled else [])
    if "combobox" in lower:
        return "combobox", (["select_item", "click"] if enabled else [])
    if "slider" in lower or "spinbox" in lower:
        return "slider", (["set_value"] if enabled else [])
    return None, []


class QtSemanticProbe(object):
    """In-process Qt semantic snapshot and non-focus-stealing action engine."""

    def __init__(self, qt=None, session_token=None):
        self.qt = qt if qt is not None else _load_qt_binding()
        self.session_token = session_token or uuid.uuid4().hex
        self.generation = 0
        self.snapshot_id = None
        self.refs = {}

    def _app(self):
        app = self.qt["QtWidgets"].QApplication.instance()
        if app is None:
            raise RuntimeError("QApplication instance is not running")
        return app

    def _collect_qml_items(self, qml_root, window_widget, refs, max_nodes):
        if qml_root is None or len(refs) >= max_nodes:
            return
        stack = [qml_root]
        visited = 0
        while stack and len(refs) < max_nodes and visited < 1200:
            item = stack.pop()
            if not self.qt["is_valid"](item):
                continue
            visited += 1
            try:
                if not item.isVisible():
                    continue
            except Exception:
                continue

            role, actions = _qml_item_role_and_actions(item)
            if role and actions:
                try:
                    w = float(item.width())
                    h = float(item.height())
                    if w > 0 and h > 0:
                        QPointF = self.qt["QtCore"].QPointF
                        scene_pos = item.mapToScene(QPointF(0, 0))
                        win_rect = _widget_screen_rect(self.qt, window_widget)
                        dpr = win_rect["dpr"] if win_rect else 1.0
                        ox = win_rect["x"] if win_rect else 0
                        oy = win_rect["y"] if win_rect else 0
                        rect = {
                            "x": int(round(ox + scene_pos.x() * dpr)),
                            "y": int(round(oy + scene_pos.y() * dpr)),
                            "width": int(round(w * dpr)),
                            "height": int(round(h * dpr)),
                            "dpr": dpr,
                        }
                        obj_name = _to_text(item.objectName())
                        label = _to_text(item.property("text")) or obj_name or _to_text(item.metaObject().className())
                        ref_id = "q%d:%d" % (self.generation, len(refs) + 1)
                        self.refs[ref_id] = {
                            "kind": "qml",
                            "target": item,
                            "actions": actions,
                            "role": role,
                            "name": label,
                            "sensitive": False,
                        }
                        refs.append({
                            "ref": ref_id,
                            "kind": "qml",
                            "role": role,
                            "qt_class": _to_text(item.metaObject().className(), 64),
                            "object_name": obj_name,
                            "name": label,
                            "actions": actions,
                            "states": {"disabled": False, "sensitive": False},
                            "rect": rect,
                            "visibility": "in_viewport",
                        })
                except Exception:
                    pass

            try:
                children = item.childItems()
                for child in reversed(children):
                    stack.append(child)
            except Exception:
                pass

    def snapshot(self, max_nodes=200, root_object_name=None):
        started = time.time()
        max_nodes = max(1, min(int(max_nodes), MAX_SNAPSHOT_NODES))
        app = self._app()
        self.generation += 1
        self.snapshot_id = "%d-%s" % (self.generation, uuid.uuid4().hex)
        self.refs = {}

        top_widgets = list(app.topLevelWidgets())
        roots = []
        for widget in top_widgets:
            if not self.qt["is_valid"](widget):
                continue
            try:
                if not widget.isVisible():
                    continue
            except Exception:
                continue
            if root_object_name:
                if _to_text(widget.objectName()) == root_object_name:
                    roots.append(widget)
            else:
                roots.append(widget)

        QWidget = self.qt["QtWidgets"].QWidget
        QQuickWidget = (
            getattr(self.qt["QtQuickWidgets"], "QQuickWidget", None)
            if self.qt["QtQuickWidgets"] is not None
            else None
        )

        refs = []
        candidate_limit = min(max_nodes * 6, 2400)
        scanned = 0
        stack = list(reversed(roots))
        while stack and len(refs) < max_nodes and scanned < candidate_limit:
            widget = stack.pop()
            if not self.qt["is_valid"](widget):
                continue
            try:
                if not widget.isVisible():
                    continue
            except Exception:
                continue
            scanned += 1

            if QQuickWidget is not None and isinstance(widget, QQuickWidget):
                try:
                    self._collect_qml_items(widget.rootObject(), widget, refs, max_nodes)
                except Exception:
                    pass

            role, actions = _widget_role_and_actions(self.qt, widget)
            if role and actions:
                rect = _widget_screen_rect(self.qt, widget)
                if rect is not None:
                    sensitive = _is_password_line_edit(self.qt, widget)
                    name = _widget_name(self.qt, widget, sensitive)
                    obj_name = _to_text(widget.objectName())
                    qt_class = _to_text(widget.metaObject().className(), 64)
                    ref_id = "q%d:%d" % (self.generation, len(refs) + 1)
                    self.refs[ref_id] = {
                        "kind": "qwidget",
                        "target": widget,
                        "actions": actions,
                        "role": role,
                        "name": name,
                        "sensitive": sensitive,
                    }
                    refs.append({
                        "ref": ref_id,
                        "kind": "qwidget",
                        "role": role,
                        "qt_class": qt_class,
                        "object_name": obj_name,
                        "name": name,
                        "actions": actions,
                        "states": {
                            "disabled": False,
                            "sensitive": sensitive,
                        },
                        "rect": rect,
                        "visibility": "in_viewport",
                    })

            try:
                children = [c for c in widget.children() if isinstance(c, QWidget)]
                for child in reversed(children):
                    stack.append(child)
            except Exception:
                pass

        elapsed_ms = round((time.time() - started) * 1000.0, 3)
        return {
            "snapshot_id": self.snapshot_id,
            "generation": self.generation,
            "complete": len(refs) < max_nodes and scanned < candidate_limit,
            "elapsed_ms": elapsed_ms,
            "scanned_widgets": scanned,
            "binding": self.qt["name"],
            "qt_version": self.qt["qt_version"],
            "refs": refs,
        }

    def _resolve_ref(self, snapshot_id, ref_id, action):
        if snapshot_id != self.snapshot_id:
            raise _ProbeError("stale_observation", "snapshot_id is no longer current")
        entry = self.refs.get(ref_id)
        if entry is None:
            raise _ProbeError("stale_observation", "semantic ref is unknown or expired")
        target = entry["target"]
        if not self.qt["is_valid"](target):
            raise _ProbeError("stale_observation", "Qt object has been destroyed")
        if action not in entry["actions"]:
            raise _ProbeError("stale_observation", "semantic ref does not allow action: %s" % action)
        try:
            if not target.isVisible() or not target.isEnabled():
                raise _ProbeError("stale_observation", "Qt object is no longer visible or enabled")
        except _ProbeError:
            raise
        except Exception:
            pass
        # Consume snapshot refs (one-shot parity with browser extension contract).
        self.refs = {}
        self.snapshot_id = None
        return entry

    def click(self, snapshot_id, ref_id):
        entry = self._resolve_ref(snapshot_id, ref_id, "click")
        target = entry["target"]
        if entry["kind"] == "qwidget" and hasattr(target, "click"):
            target.click()
        elif entry["kind"] == "qml" and hasattr(target, "click"):
            target.click()
        else:
            # Fallback: invoke clicked() via QMetaObject without stealing focus.
            QMetaObject = self.qt["QtCore"].QMetaObject
            invoked = QMetaObject.invokeMethod(target, "click")
            if not invoked:
                raise _ProbeError("unsupported_control", "Qt control does not expose click()")
        return {
            "action_attempted": True,
            "in_process_dispatched": True,
            "physical_input_sent": False,
            "focus_stolen": False,
        }

    def type_text(self, snapshot_id, ref_id, text, replace=True):
        if not isinstance(text, _TEXT_TYPE) or len(text) > MAX_TEXT_CHARS:
            raise _ProbeError("invalid_request", "text exceeds bounds")
        if replace is not True:
            raise _ProbeError("invalid_request", "type currently requires replace=true")
        entry = self._resolve_ref(snapshot_id, ref_id, "type")
        if entry["sensitive"]:
            raise _ProbeError("trusted_human_required", "password fields remain a trusted human boundary")
        target = entry["target"]
        if hasattr(target, "setText"):
            target.setText(text)
        elif hasattr(target, "setPlainText"):
            target.setPlainText(text)
        elif hasattr(target, "setEditText"):
            target.setEditText(text)
        elif hasattr(target, "setProperty"):
            target.setProperty("text", text)
        else:
            raise _ProbeError("unsupported_control", "Qt control is not a supported text input")
        return {
            "action_attempted": True,
            "in_process_dispatched": True,
            "physical_input_sent": False,
            "focus_stolen": False,
        }

    def set_value(self, snapshot_id, ref_id, value):
        entry = self._resolve_ref(snapshot_id, ref_id, "set_value")
        target = entry["target"]
        if hasattr(target, "setValue"):
            target.setValue(value)
        elif hasattr(target, "setProperty"):
            target.setProperty("value", value)
        else:
            raise _ProbeError("unsupported_control", "Qt control does not support setValue")
        return {
            "action_attempted": True,
            "in_process_dispatched": True,
            "physical_input_sent": False,
            "focus_stolen": False,
        }

    def select_item(self, snapshot_id, ref_id, text=None, index=None):
        entry = self._resolve_ref(snapshot_id, ref_id, "select_item")
        target = entry["target"]
        W = self.qt["QtWidgets"]
        QComboBox = getattr(W, "QComboBox", None)
        QTabBar = getattr(W, "QTabBar", None)
        QAbstractItemView = getattr(W, "QAbstractItemView", None)

        if QComboBox is not None and isinstance(target, QComboBox):
            if index is not None:
                target.setCurrentIndex(int(index))
            elif text is not None:
                found = target.findText(_to_text(text))
                if found < 0:
                    raise _ProbeError("item_not_found", "combo item not found")
                target.setCurrentIndex(found)
            else:
                raise _ProbeError("invalid_request", "select_item requires text or index")
            return {"action_attempted": True, "in_process_dispatched": True, "focus_stolen": False}

        if QTabBar is not None and isinstance(target, QTabBar):
            if index is not None:
                target.setCurrentIndex(int(index))
            elif text is not None:
                want = _to_text(text)
                matched = -1
                for i in range(target.count()):
                    if _to_text(target.tabText(i)).replace("&", "") == want:
                        matched = i
                        break
                if matched < 0:
                    raise _ProbeError("item_not_found", "tab not found")
                target.setCurrentIndex(matched)
            else:
                raise _ProbeError("invalid_request", "select_item requires text or index")
            return {"action_attempted": True, "in_process_dispatched": True, "focus_stolen": False}

        if QAbstractItemView is not None and isinstance(target, QAbstractItemView):
            model = target.model()
            if model is None:
                raise _ProbeError("unsupported_control", "item view has no model")
            if text is not None:
                want = _to_text(text)
                idx = self._find_model_index(model, want)
                if idx is None or not idx.isValid():
                    raise _ProbeError("item_not_found", "model item not found")
                target.setCurrentIndex(idx)
                return {"action_attempted": True, "in_process_dispatched": True, "focus_stolen": False}
            if index is not None:
                idx = model.index(int(index), 0)
                if not idx.isValid():
                    raise _ProbeError("item_not_found", "model row index out of range")
                target.setCurrentIndex(idx)
                return {"action_attempted": True, "in_process_dispatched": True, "focus_stolen": False}
            raise _ProbeError("invalid_request", "select_item requires text or index")

        raise _ProbeError("unsupported_control", "Qt control does not support select_item")

    def _find_model_index(self, model, want_text, parent=None, max_scan=5000):
        QModelIndex = self.qt["QtCore"].QModelIndex
        root = parent if parent is not None else QModelIndex()
        queue = [root]
        scanned = 0
        while queue and scanned < max_scan:
            curr = queue.pop(0)
            rows = model.rowCount(curr)
            for row in range(rows):
                if scanned >= max_scan:
                    break
                scanned += 1
                idx = model.index(row, 0, curr)
                if not idx.isValid():
                    continue
                if _to_text(model.data(idx)) == want_text:
                    return idx
                if model.hasChildren(idx):
                    queue.append(idx)
        return None

    def handle_request(self, payload):
        if not isinstance(payload, dict):
            return self._err("invalid_request", "request must be a JSON object")
        if payload.get("schema") != PROTOCOL_SCHEMA:
            return self._err("invalid_request", "unsupported probe schema")
        if payload.get("token") != self.session_token:
            return self._err("unauthorized", "session token mismatch")

        method = payload.get("method")
        try:
            if method == "ping":
                return {
                    "ok": True,
                    "result": {
                        "schema": PROTOCOL_SCHEMA,
                        "pid": os.getpid(),
                        "binding": self.qt["name"],
                        "qt_version": self.qt["qt_version"],
                        "python_version": "%d.%d.%d" % sys.version_info[:3],
                        "qml_available": self.qt["QtQuick"] is not None,
                    },
                }
            if method == "snapshot":
                return {
                    "ok": True,
                    "result": self.snapshot(
                        max_nodes=payload.get("max_nodes", 200),
                        root_object_name=payload.get("root_object_name"),
                    ),
                }
            if method == "click":
                return {
                    "ok": True,
                    "result": self.click(payload.get("snapshot_id"), payload.get("ref")),
                }
            if method == "type":
                return {
                    "ok": True,
                    "result": self.type_text(
                        payload.get("snapshot_id"),
                        payload.get("ref"),
                        payload.get("text"),
                        payload.get("replace", True),
                    ),
                }
            if method == "set_value":
                return {
                    "ok": True,
                    "result": self.set_value(
                        payload.get("snapshot_id"),
                        payload.get("ref"),
                        payload.get("value"),
                    ),
                }
            if method == "select_item":
                return {
                    "ok": True,
                    "result": self.select_item(
                        payload.get("snapshot_id"),
                        payload.get("ref"),
                        text=payload.get("text"),
                        index=payload.get("index"),
                    ),
                }
            return self._err("invalid_request", "unsupported method: %s" % method)
        except _ProbeError as exc:
            return self._err(exc.code, exc.message)
        except Exception as exc:
            return self._err("probe_error", _to_text(exc))

    @staticmethod
    def _err(code, message):
        return {"ok": False, "error": {"code": code, "message": _to_text(message)}}


class _ProbeError(Exception):
    def __init__(self, code, message):
        super(_ProbeError, self).__init__(message)
        self.code = code
        self.message = message


class QtLocalProbeServer(object):
    """QLocalServer wrapper running natively on the Qt GUI event loop."""

    def __init__(self, pipe_name=None, session_token=None, qt=None):
        self.probe = QtSemanticProbe(qt=qt, session_token=session_token)
        self.qt = self.probe.qt
        self.pipe_name = pipe_name or ("dcc-cua-qt-%d" % os.getpid())
        self._server = None
        self._buffers = {}

    def start(self):
        QLocalServer = self.qt["QtNetwork"].QLocalServer
        QLocalServer.removeServer(self.pipe_name)
        server = QLocalServer()
        if not server.listen(self.pipe_name):
            raise RuntimeError("QLocalServer failed to listen on %s: %s" % (self.pipe_name, server.errorString()))
        server.newConnection.connect(self._on_new_connection)
        self._server = server
        return {
            "pipe_name": self.pipe_name,
            "token": self.probe.session_token,
            "pid": os.getpid(),
            "binding": self.qt["name"],
            "qt_version": self.qt["qt_version"],
        }

    def stop(self):
        if self._server is not None:
            self._server.close()
            self._server = None
        self._buffers.clear()

    def _on_new_connection(self):
        while self._server is not None and self._server.hasPendingConnections():
            sock = self._server.nextPendingConnection()
            self._buffers[sock] = bytearray()
            sock.readyRead.connect(lambda s=sock: self._on_ready_read(s))
            sock.disconnected.connect(lambda s=sock: self._on_disconnected(s))

    def _on_ready_read(self, sock):
        buf = self._buffers.get(sock)
        if buf is None:
            return
        chunk = bytes(sock.readAll().data())
        buf.extend(chunk)
        if len(buf) > MAX_LINE_BYTES:
            sock.disconnectFromServer()
            return
        while b"\n" in buf:
            idx = buf.index(b"\n")
            raw_line = bytes(buf[:idx])
            del buf[: idx + 1]
            try:
                req = json.loads(raw_line.decode("utf-8"))
                resp = self.probe.handle_request(req)
            except Exception as exc:
                resp = self.probe._err("invalid_request", "malformed JSON: %s" % exc)
            encoded = (json.dumps(resp) + "\n").encode("utf-8")
            sock.write(encoded)
            sock.flush()

    def _on_disconnected(self, sock):
        self._buffers.pop(sock, None)
        try:
            sock.deleteLater()
        except Exception:
            pass


_ACTIVE_SERVER = None


def start_probe(pipe_name=None, session_token=None):
    """Idempotent entry point for Maya/Houdini/Nuke/3dsMax startup scripts."""
    global _ACTIVE_SERVER
    if _ACTIVE_SERVER is not None:
        return {
            "pipe_name": _ACTIVE_SERVER.pipe_name,
            "token": _ACTIVE_SERVER.probe.session_token,
            "pid": os.getpid(),
            "binding": _ACTIVE_SERVER.qt["name"],
            "qt_version": _ACTIVE_SERVER.qt["qt_version"],
        }
    server = QtLocalProbeServer(pipe_name=pipe_name, session_token=session_token)
    info = server.start()
    _ACTIVE_SERVER = server
    return info


def stop_probe():
    global _ACTIVE_SERVER
    if _ACTIVE_SERVER is not None:
        _ACTIVE_SERVER.stop()
        _ACTIVE_SERVER = None
