#!/usr/bin/env python3
"""Native Linux IBus engine entry point (`ibus-engine-bornoflow`) for Wayland & X11."""

from __future__ import annotations

import signal
import sys
from pathlib import Path
from typing import Any

# Ensure sibling modules resolve cleanly when launched from /usr/local/libexec or repo.
_MODULE_DIR = Path(__file__).resolve().parent
if str(_MODULE_DIR) not in sys.path:
    sys.path.insert(0, str(_MODULE_DIR))

import gi  # noqa: E402

gi.require_version("IBus", "1.0")
from gi.repository import GLib, IBus  # noqa: E402

from daemon_client import DaemonClient  # noqa: E402
from input_controller import BornoInputController  # noqa: E402

COMPONENT_NAME = "org.freedesktop.IBus.BornoFlow"
ENGINE_NAME = "bornoflow"
PROP_BANGLA_NUMERALS = "bangla_numerals"


class BornoIBusEngine(IBus.Engine):
    """Thin IBus.Engine adapter wired to `BornoInputController` and `DaemonClient`."""

    __gtype_name__ = "BornoIBusEngine"
    _shared_daemon: DaemonClient | None = None

    def __init__(self) -> None:
        super().__init__()
        if BornoIBusEngine._shared_daemon is None:
            BornoIBusEngine._shared_daemon = DaemonClient()

        self.lookup_table = IBus.LookupTable.new(
            page_size=5,
            cursor_pos=0,
            cursor_visible=True,
            round=True,
        )
        self.lookup_table.set_orientation(IBus.Orientation.VERTICAL)

        self.prop_list = IBus.PropList()
        self.numerals_prop = IBus.Property.new(
            PROP_BANGLA_NUMERALS,
            IBus.PropType.TOGGLE,
            IBus.Text.new_from_string("Bangla Numerals (০-৯)"),
            "",
            IBus.Text.new_from_string("Convert 0-9 to Bengali numerals (০-৯) in Bangla mode"),
            True,
            True,
            IBus.PropState.CHECKED,
            None,
        )
        self.prop_list.append(self.numerals_prop)

        self.controller = BornoInputController(
            daemon=BornoIBusEngine._shared_daemon,
            adapter=self,
            bangla_numerals=True,
            limit=5,
        )
        self.controller.sync_config()

    # --- EngineAdapter callbacks ---

    def commit_text(self, text: str) -> None:
        if text:
            super().commit_text(IBus.Text.new_from_string(text))

    def update_preedit(self, text: str, visible: bool) -> None:
        if not visible or not text:
            self.hide_preedit_text()
            return
        preedit = IBus.Text.new_from_string(text)
        preedit.append_attribute(
            IBus.AttrType.UNDERLINE,
            IBus.AttrUnderline.SINGLE,
            0,
            len(text),
        )
        self.update_preedit_text(preedit, len(text), True)

    def update_lookup(
        self,
        candidates: list[dict[str, Any]],
        cursor_pos: int,
        visible: bool,
        is_next_word: bool,
    ) -> None:
        if not visible or not candidates:
            self.hide_lookup_table()
            self.hide_auxiliary_text()
            return

        self.lookup_table.clear()
        for idx, cand in enumerate(candidates):
            word = str(cand.get("text", ""))
            self.lookup_table.append_candidate(IBus.Text.new_from_string(word))
            # Show 1-5 labels only when composing; blank labels clarify digits type ০-৯ in Next-Word mode.
            label = "" if is_next_word else str(idx + 1)
            self.lookup_table.set_label(idx, IBus.Text.new_from_string(label))

        self.lookup_table.set_cursor_pos(cursor_pos)
        self.update_lookup_table(self.lookup_table, True)

        if is_next_word:
            self.update_auxiliary_text(IBus.Text.new_from_string("Next word"), True)
        elif self.controller.state.buffer:
            self.update_auxiliary_text(
                IBus.Text.new_from_string(self.controller.state.buffer), True
            )
        else:
            self.hide_auxiliary_text()

    def update_numerals_prop(self, enabled: bool) -> None:
        self.numerals_prop.set_state(
            IBus.PropState.CHECKED if enabled else IBus.PropState.UNCHECKED
        )
        self.update_property(self.numerals_prop)

    # --- IBus.Engine virtual methods ---

    def do_process_key_event(self, keyval: int, keycode: int, state: int) -> bool:
        return self.controller.process_key_event(keyval, keycode, state)

    def do_focus_in(self) -> None:
        self.register_properties(self.prop_list)

    def do_focus_out(self) -> None:
        self.controller.focus_out()

    def do_reset(self) -> None:
        self.controller.reset()

    def do_candidate_clicked(self, index: int, _button: int, _state: int) -> None:
        self.controller.candidate_clicked(index)

    def do_property_activate(self, prop_name: str, prop_state: int) -> None:
        if prop_name == PROP_BANGLA_NUMERALS:
            self.controller.set_bangla_numerals(prop_state == IBus.PropState.CHECKED)


def main() -> int:
    exec_by_ibus = "--ibus" in sys.argv
    IBus.init()
    bus = IBus.Bus()
    if not bus.is_connected():
        print("BornoFlow: unable to connect to IBus daemon.", file=sys.stderr)
        return 1

    factory = IBus.Factory.new(bus.get_connection())
    factory.add_engine(ENGINE_NAME, BornoIBusEngine)

    loop = GLib.MainLoop()

    def _shutdown(*_args: object) -> None:
        if BornoIBusEngine._shared_daemon is not None:
            BornoIBusEngine._shared_daemon.close()
        loop.quit()

    bus.connect("disconnected", _shutdown)
    signal.signal(signal.SIGINT, _shutdown)
    signal.signal(signal.SIGTERM, _shutdown)

    if exec_by_ibus:
        bus.request_name(COMPONENT_NAME, 0)
    else:
        component = IBus.Component.new(
            COMPONENT_NAME,
            "BornoFlow Smart Bengali Phonetic IME",
            "0.1.0",
            "MIT",
            "BornoFlow",
            "",
            str(Path(__file__).resolve()),
            "bornoflow",
        )
        engine_desc = IBus.EngineDesc.new(
            ENGINE_NAME,
            "BornoFlow (Smart Phonetic)",
            "Offline Bengali phonetic IME with English loanwords and predictions",
            "bn",
            "MIT",
            "BornoFlow",
            "",
            "us",
        )
        component.add_engine(engine_desc)
        bus.register_component(component)

    try:
        loop.run()
    finally:
        if BornoIBusEngine._shared_daemon is not None:
            BornoIBusEngine._shared_daemon.close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
