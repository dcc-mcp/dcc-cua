# -*- coding: utf-8 -*-
"""Automated integration & latency benchmark test for dcc_cua_qt_probe.

Runs directly under Maya 2020 (Py2.7 + PySide2), Maya 2024 (Py3.10 + PySide2),
Maya 2026 (Py3.11 + PySide6), or any Python environment with PySide/PyQt.
"""

from __future__ import print_function, unicode_literals

import json
import os
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import dcc_cua_qt_probe as probe_mod


def _send_rpc(qt, pipe_name, payload):
    QLocalSocket = qt["QtNetwork"].QLocalSocket
    sock = QLocalSocket()
    sock.connectToServer(pipe_name)
    assert sock.waitForConnected(2000), "Failed to connect to QLocalServer: %s" % sock.errorString()

    raw = (json.dumps(payload) + "\n").encode("utf-8")
    sock.write(raw)
    sock.flush()

    app = qt["QtWidgets"].QApplication.instance()
    buf = bytearray()
    deadline = time.time() + 3.0
    while b"\n" not in buf and time.time() < deadline:
        app.processEvents()
        if sock.waitForReadyRead(20):
            buf.extend(bytes(sock.readAll().data()))
    sock.disconnectFromServer()
    assert b"\n" in buf, "Timed out waiting for probe response"
    return json.loads(buf.split(b"\n", 1)[0].decode("utf-8"))


def run_suite():
    qt = probe_mod._load_qt_binding()
    W = qt["QtWidgets"]
    app = W.QApplication.instance() or W.QApplication(sys.argv)

    # Build a realistic DCC-style window (toolbar buttons, inputs, password, spinbox, combobox, Outliner tree)
    win = W.QWidget()
    win.setObjectName("dccCuaTestWindow")
    win.setWindowTitle("DCC CUA Qt Probe Benchmark")
    layout = W.QVBoxLayout(win)

    clicked_state = {"count": 0}
    btn = W.QPushButton("Render Frame")
    btn.setObjectName("renderFrameBtn")
    btn.clicked.connect(lambda *_: clicked_state.__setitem__("count", clicked_state["count"] + 1))
    layout.addWidget(btn)

    line_edit = W.QLineEdit()
    line_edit.setObjectName("sceneNameEdit")
    line_edit.setPlaceholderText("Scene Name")
    layout.addWidget(line_edit)

    pwd_edit = W.QLineEdit()
    pwd_edit.setObjectName("apiTokenEdit")
    pwd_edit.setEchoMode(probe_mod._qt_enum(W.QLineEdit, "EchoMode", "Password", 2))
    pwd_edit.setText("super-secret-do-not-leak")
    layout.addWidget(pwd_edit)

    spin = W.QSpinBox()
    spin.setObjectName("frameRangeSpin")
    spin.setRange(1, 10000)
    spin.setValue(1)
    layout.addWidget(spin)

    combo = W.QComboBox()
    combo.setObjectName("rendererCombo")
    combo.addItems(["Arnold", "Redshift", "Karma", "Cycles"])
    layout.addWidget(combo)

    tree = W.QTreeWidget()
    tree.setObjectName("mayaOutlinerTree")
    tree.setHeaderLabel("Outliner")
    for i in range(500):
        item = W.QTreeWidgetItem(["pCube_%04d" % i])
        tree.addTopLevelItem(item)
    layout.addWidget(tree)

    win.resize(420, 540)
    win.show()
    app.processEvents()

    pipe_name = "dcc-cua-qt-test-%d" % os.getpid()
    server = probe_mod.QtLocalProbeServer(pipe_name=pipe_name, session_token="tok-test-1", qt=qt)
    info = server.start()

    try:
        def rpc(method, **kwargs):
            req = {
                "schema": probe_mod.PROTOCOL_SCHEMA,
                "token": "tok-test-1",
                "method": method,
            }
            req.update(kwargs)
            return _send_rpc(qt, pipe_name, req)

        # 1. Ping & auth rejection
        bad_auth = _send_rpc(qt, pipe_name, {
            "schema": probe_mod.PROTOCOL_SCHEMA,
            "token": "wrong",
            "method": "ping",
        })
        assert bad_auth["ok"] is False and bad_auth["error"]["code"] == "unauthorized"

        ping = rpc("ping")
        assert ping["ok"] is True
        assert ping["result"]["binding"] == info["binding"]

        # 2. Snapshot benchmark + credential redaction check
        t0 = time.time()
        snap = rpc("snapshot", max_nodes=200, root_object_name="dccCuaTestWindow")
        roundtrip_ms = (time.time() - t0) * 1000.0
        assert snap["ok"] is True, snap
        refs = snap["result"]["refs"]
        by_obj = dict((r["object_name"], r) for r in refs)

        assert "renderFrameBtn" in by_obj
        assert "sceneNameEdit" in by_obj
        assert "apiTokenEdit" in by_obj
        assert "frameRangeSpin" in by_obj
        assert "rendererCombo" in by_obj
        assert "mayaOutlinerTree" in by_obj

        # Password field must be marked sensitive and must NEVER leak its value
        assert by_obj["apiTokenEdit"]["states"]["sensitive"] is True
        assert "super-secret-do-not-leak" not in json.dumps(snap)

        # 3. Click button without stealing focus + verify one-shot ref consumption
        snap_id = snap["result"]["snapshot_id"]
        btn_ref = by_obj["renderFrameBtn"]["ref"]
        click_res = rpc("click", snapshot_id=snap_id, ref=btn_ref)
        assert click_res["ok"] is True
        assert click_res["result"]["focus_stolen"] is False
        assert clicked_state["count"] == 1

        replay = rpc("click", snapshot_id=snap_id, ref=btn_ref)
        assert replay["ok"] is False and replay["error"]["code"] == "stale_observation"

        # 4. Reject typing into password field
        snap2 = rpc("snapshot", max_nodes=200, root_object_name="dccCuaTestWindow")["result"]
        by_obj2 = dict((r["object_name"], r) for r in snap2["refs"])
        pwd_res = rpc("type", snapshot_id=snap2["snapshot_id"], ref=by_obj2["apiTokenEdit"]["ref"], text="x", replace=True)
        assert pwd_res["ok"] is False and pwd_res["error"]["code"] == "trusted_human_required"

        # 5. Type into normal line edit
        snap3 = rpc("snapshot", max_nodes=200, root_object_name="dccCuaTestWindow")["result"]
        by_obj3 = dict((r["object_name"], r) for r in snap3["refs"])
        type_res = rpc("type", snapshot_id=snap3["snapshot_id"], ref=by_obj3["sceneNameEdit"]["ref"], text="shot_010_v03.ma", replace=True)
        assert type_res["ok"] is True
        assert line_edit.text() == "shot_010_v03.ma"

        # 6. Set spinbox numeric value directly
        snap4 = rpc("snapshot", max_nodes=200, root_object_name="dccCuaTestWindow")["result"]
        by_obj4 = dict((r["object_name"], r) for r in snap4["refs"])
        spin_res = rpc("set_value", snapshot_id=snap4["snapshot_id"], ref=by_obj4["frameRangeSpin"]["ref"], value=1048)
        assert spin_res["ok"] is True
        assert spin.value() == 1048

        # 7. Select ComboBox item
        snap5 = rpc("snapshot", max_nodes=200, root_object_name="dccCuaTestWindow")["result"]
        by_obj5 = dict((r["object_name"], r) for r in snap5["refs"])
        combo_res = rpc("select_item", snapshot_id=snap5["snapshot_id"], ref=by_obj5["rendererCombo"]["ref"], text="Karma")
        assert combo_res["ok"] is True
        assert combo.currentText() == "Karma"

        # 8. Select deep item #487 inside 500-item Outliner QTreeWidget without scrolling
        snap6 = rpc("snapshot", max_nodes=200, root_object_name="dccCuaTestWindow")["result"]
        by_obj6 = dict((r["object_name"], r) for r in snap6["refs"])
        t_sel = time.time()
        tree_res = rpc("select_item", snapshot_id=snap6["snapshot_id"], ref=by_obj6["mayaOutlinerTree"]["ref"], text="pCube_0487")
        sel_ms = (time.time() - t_sel) * 1000.0
        assert tree_res["ok"] is True
        assert tree.currentItem().text(0) == "pCube_0487"

        print(
            "PASS [%s | Qt %s | Py %s] snapshot_in_proc=%.2fms ipc_roundtrip=%.2fms tree_select_487=%.2fms refs=%d"
            % (
                ping["result"]["binding"],
                ping["result"]["qt_version"],
                ping["result"]["python_version"],
                snap["result"]["elapsed_ms"],
                roundtrip_ms,
                sel_ms,
                len(refs),
            )
        )
    finally:
        server.stop()
        win.close()
        app.processEvents()


if __name__ == "__main__":
    run_suite()
