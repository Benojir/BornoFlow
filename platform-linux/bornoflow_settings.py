#!/usr/bin/env python3
"""BornoFlow Linux Settings helper (CLI + optional GTK3 desktop dialog).

Works cleanly in two modes:
- CLI mode (`--get-config`, `--set key=val`, `--list-snippets`, `--add-snippet`,
  `--delete-snippet`, `--list-learned`, `--delete-learned`) — zero GTK needed.
- GUI mode (`--gui` or default when launched by IBus Preferences `<setup>`).
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path
from typing import Any

_MODULE_DIR = Path(__file__).resolve().parent
if str(_MODULE_DIR) not in sys.path:
    sys.path.insert(0, str(_MODULE_DIR))

from daemon_client import DaemonClient  # noqa: E402

BOOL_KEYS = {
    "bangla_numerals",
    "next_word_prediction",
    "auto_learn",
    "emoji_suggestions",
    "start_with_windows",
}


def _parse_bool(raw: str) -> bool:
    low = raw.strip().lower()
    if low in ("1", "true", "yes", "on"):
        return True
    if low in ("0", "false", "no", "off"):
        return False
    raise ValueError(f"Invalid boolean value: {raw!r}")


def _run_cli(args: argparse.Namespace, daemon: DaemonClient) -> int:
    if args.get_config:
        cfg = daemon.get_config()
        if cfg is None:
            print("Failed to read config from borno-daemon.", file=sys.stderr)
            return 1
        print(json.dumps(cfg, indent=2, ensure_ascii=False))
        return 0

    if args.set:
        cfg = daemon.get_config()
        if cfg is None:
            print("Failed to load config from borno-daemon.", file=sys.stderr)
            return 1
        for pair in args.set:
            if "=" not in pair:
                print(f"Expected key=value, got: {pair}", file=sys.stderr)
                return 1
            key, raw_val = pair.split("=", 1)
            key = key.strip()
            if key in BOOL_KEYS:
                cfg[key] = _parse_bool(raw_val)
            elif key == "popup_font_size":
                cfg[key] = int(raw_val)
            elif key in ("theme", "toggle_hotkey"):
                cfg[key] = raw_val.strip()
            else:
                print(f"Unknown setting key: {key}", file=sys.stderr)
                return 1
        saved = daemon.save_config(cfg)
        if saved is None:
            print("Failed to save config.", file=sys.stderr)
            return 1
        print(json.dumps(saved, indent=2, ensure_ascii=False))
        return 0

    if args.list_snippets:
        print(json.dumps(daemon.list_snippets(), indent=2, ensure_ascii=False))
        return 0

    if args.add_snippet:
        trigger, expansion = args.add_snippet
        ok = daemon.upsert_snippet(trigger, expansion)
        print("OK" if ok else "FAILED")
        return 0 if ok else 1

    if args.delete_snippet:
        ok = daemon.delete_snippet(args.delete_snippet)
        print("Deleted" if ok else "Not found")
        return 0 if ok else 1

    if args.list_learned:
        print(json.dumps(daemon.list_learned_words(100), indent=2, ensure_ascii=False))
        return 0

    if args.delete_learned:
        roman, bangla = args.delete_learned
        ok = daemon.delete_learned_word(roman, bangla)
        print("Deleted" if ok else "Not found")
        return 0 if ok else 1

    return -1


def _run_gtk_gui(daemon: DaemonClient) -> int:
    try:
        import gi

        gi.require_version("Gtk", "3.0")
        from gi.repository import Gtk
    except Exception as exc:
        print(
            f"GTK3 not available ({exc}). Use CLI flags instead (run with --help).",
            file=sys.stderr,
        )
        return 1

    cfg: dict[str, Any] = daemon.get_config() or {
        "bangla_numerals": True,
        "next_word_prediction": True,
        "auto_learn": True,
        "emoji_suggestions": True,
        "theme": "auto",
        "popup_font_size": 16,
        "toggle_hotkey": "both",
        "start_with_windows": False,
    }

    win = Gtk.Window(title="BornoFlow Settings")
    win.set_default_size(460, 520)
    win.set_border_width(14)

    for icon_candidate in (
        Path("/usr/local/share/bornoflow/bornoflow.png"),
        Path("/usr/share/icons/hicolor/256x256/apps/bornoflow.png"),
        _MODULE_DIR.parent / "assets" / "icons" / "bornoflow_256.png",
        _MODULE_DIR.parent / "assets" / "icons" / "bornoflow.png",
    ):
        if icon_candidate.exists():
            try:
                win.set_icon_from_file(str(icon_candidate))
            except Exception:
                pass
            break

    vbox = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10)
    win.add(vbox)

    chk_num = Gtk.CheckButton(label="Bangla Numerals (০-৯)")
    chk_num.set_active(bool(cfg.get("bangla_numerals", True)))
    chk_next = Gtk.CheckButton(label="Next-Word Prediction")
    chk_next.set_active(bool(cfg.get("next_word_prediction", True)))
    chk_learn = Gtk.CheckButton(label="Auto-Learn My Words")
    chk_learn.set_active(bool(cfg.get("auto_learn", True)))
    chk_emoji = Gtk.CheckButton(label="Emoji Suggestions (:hasi, :smile)")
    chk_emoji.set_active(bool(cfg.get("emoji_suggestions", True)))

    for w in (chk_num, chk_next, chk_learn, chk_emoji):
        vbox.pack_start(w, False, False, 0)

    # Snippets section
    vbox.pack_start(Gtk.Label(label="Custom Snippets (Trigger → Expansion)", xalign=0), False, False, 4)
    snip_store = Gtk.ListStore(str, str)
    snip_view = Gtk.TreeView(model=snip_store)
    snip_view.append_column(Gtk.TreeViewColumn("Trigger", Gtk.CellRendererText(), text=0))
    snip_view.append_column(Gtk.TreeViewColumn("Expansion", Gtk.CellRendererText(), text=1))
    snip_scroll = Gtk.ScrolledWindow()
    snip_scroll.set_min_content_height(110)
    snip_scroll.add(snip_view)
    vbox.pack_start(snip_scroll, True, True, 0)

    def refresh_snippets() -> None:
        snip_store.clear()
        for item in daemon.list_snippets():
            snip_store.append([str(item.get("trigger", "")), str(item.get("expansion", ""))])

    refresh_snippets()

    snip_row = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=6)
    ent_trig = Gtk.Entry()
    ent_trig.set_placeholder_text("trigger")
    ent_exp = Gtk.Entry()
    ent_exp.set_placeholder_text("expansion")
    btn_add = Gtk.Button(label="Add")
    btn_del = Gtk.Button(label="Delete")

    def on_add(_btn: object) -> None:
        t, e = ent_trig.get_text().strip(), ent_exp.get_text().strip()
        if t and e:
            daemon.upsert_snippet(t, e)
            ent_trig.set_text("")
            ent_exp.set_text("")
            refresh_snippets()

    def on_del(_btn: object) -> None:
        sel = snip_view.get_selection()
        model, it = sel.get_selected()
        if it is not None:
            daemon.delete_snippet(model[it][0])
            refresh_snippets()

    btn_add.connect("clicked", on_add)
    btn_del.connect("clicked", on_del)
    snip_row.pack_start(ent_trig, False, False, 0)
    snip_row.pack_start(ent_exp, True, True, 0)
    snip_row.pack_start(btn_add, False, False, 0)
    snip_row.pack_start(btn_del, False, False, 0)
    vbox.pack_start(snip_row, False, False, 0)

    # Bottom Save/Close
    actions = Gtk.Box(orientation=Gtk.Orientation.HORIZONTAL, spacing=8)
    btn_save = Gtk.Button(label="Save")
    btn_close = Gtk.Button(label="Close")

    def on_save(_btn: object) -> None:
        cfg["bangla_numerals"] = chk_num.get_active()
        cfg["next_word_prediction"] = chk_next.get_active()
        cfg["auto_learn"] = chk_learn.get_active()
        cfg["emoji_suggestions"] = chk_emoji.get_active()
        daemon.save_config(cfg)

    btn_save.connect("clicked", on_save)
    btn_close.connect("clicked", lambda _b: Gtk.main_quit())
    actions.pack_end(btn_close, False, False, 0)
    actions.pack_end(btn_save, False, False, 0)
    vbox.pack_start(actions, False, False, 4)

    win.connect("destroy", Gtk.main_quit)
    win.show_all()
    Gtk.main()
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="BornoFlow Linux Settings (CLI & GTK3)")
    parser.add_argument("--get-config", action="store_true", help="Print current config JSON")
    parser.add_argument("--set", nargs="+", metavar="KEY=VAL", help="Update config setting(s)")
    parser.add_argument("--list-snippets", action="store_true", help="List custom snippets")
    parser.add_argument("--add-snippet", nargs=2, metavar=("TRIGGER", "EXPANSION"))
    parser.add_argument("--delete-snippet", metavar="TRIGGER")
    parser.add_argument("--list-learned", action="store_true", help="List learned words")
    parser.add_argument("--delete-learned", nargs=2, metavar=("ROMAN", "BANGLA"))
    parser.add_argument("--gui", action="store_true", help="Open GTK3 settings dialog")
    args = parser.parse_args()

    with DaemonClient(timeout_s=1.0) as daemon:
        if not args.gui:
            code = _run_cli(args, daemon)
            if code >= 0:
                return code
        return _run_gtk_gui(daemon)


if __name__ == "__main__":
    raise SystemExit(main())
