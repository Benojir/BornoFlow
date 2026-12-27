"""Resilient persistent NDJSON subprocess client for BornoFlow's `borno-daemon`.

Supports both installed Linux paths (`/usr/local/share/bornoflow/`) and local
development workspaces on Linux and Windows. All reads are strictly bounded by
a timeout (using a background reader thread + queue) so typing can never hang.
"""

from __future__ import annotations

import json
import os
import queue
import subprocess
import sys
import threading
import time
from pathlib import Path
from typing import Any

PROTOCOL_VERSION = 1
DEFAULT_TIMEOUT_S = 0.15
RESTART_COOLDOWN_S = 0.5
INSTALL_DIR = Path("/usr/local/share/bornoflow")


def _exe_name() -> str:
    return "borno-daemon.exe" if sys.platform == "win32" else "borno-daemon"


def resolve_daemon_paths(
    daemon_path: Path | str | None = None,
    base_db_path: Path | str | None = None,
) -> tuple[Path, Path]:
    """Locate the compiled `borno-daemon` binary and `borno_base.db`."""
    here = Path(__file__).resolve().parent
    repo_root = here.parent
    exe = _exe_name()

    if daemon_path is None:
        env_daemon = os.environ.get("BORNOFLOW_DAEMON")
        if env_daemon:
            daemon_path = Path(env_daemon)
        else:
            candidates = [
                INSTALL_DIR / exe,
                here / exe,
                repo_root / "core-engine" / "target" / "release" / exe,
                repo_root / "core-engine" / "target" / "debug" / exe,
            ]
            daemon_path = next((p for p in candidates if p.exists()), candidates[0])
    else:
        daemon_path = Path(daemon_path)

    if base_db_path is None:
        env_db = os.environ.get("BORNOFLOW_BASE_DB")
        if env_db:
            base_db_path = Path(env_db)
        else:
            db_candidates = [
                INSTALL_DIR / "borno_base.db",
                here / "borno_base.db",
                repo_root / "assets" / "dict" / "borno_base.db",
            ]
            base_db_path = next((p for p in db_candidates if p.exists()), db_candidates[0])
    else:
        base_db_path = Path(base_db_path)

    return daemon_path, base_db_path


class DaemonClient:
    """Thread-safe persistent NDJSON client with timeout & auto-restart."""

    def __init__(
        self,
        daemon_path: Path | str | None = None,
        base_db_path: Path | str | None = None,
        user_db_path: Path | str | None = None,
        timeout_s: float = DEFAULT_TIMEOUT_S,
    ) -> None:
        self.daemon_path, self.base_db_path = resolve_daemon_paths(daemon_path, base_db_path)
        self.user_db_path = Path(user_db_path) if user_db_path else None
        self.timeout_s = timeout_s

        self._lock = threading.Lock()
        self._proc: subprocess.Popen[str] | None = None
        self._lines: queue.Queue[str | None] = queue.Queue()
        self._reader: threading.Thread | None = None
        self._last_start_attempt = 0.0

    def _start_locked(self) -> bool:
        if self._proc is not None and self._proc.poll() is None:
            return True

        now = time.monotonic()
        if now - self._last_start_attempt < RESTART_COOLDOWN_S:
            return False
        self._last_start_attempt = now

        self._stop_locked()
        if not self.daemon_path.exists():
            return False

        env = os.environ.copy()
        if self.base_db_path.exists():
            env["BORNOFLOW_BASE_DB"] = str(self.base_db_path)
        if self.user_db_path is not None:
            env["BORNOFLOW_USER_DB"] = str(self.user_db_path)

        kwargs: dict[str, Any] = {
            "stdin": subprocess.PIPE,
            "stdout": subprocess.PIPE,
            "stderr": subprocess.DEVNULL,
            "text": True,
            "encoding": "utf-8",
            "errors": "replace",
            "bufsize": 1,
            "env": env,
        }
        if sys.platform == "win32":
            kwargs["creationflags"] = getattr(subprocess, "CREATE_NO_WINDOW", 0)

        try:
            proc = subprocess.Popen([str(self.daemon_path)], **kwargs)
        except OSError:
            self._proc = None
            return False

        self._proc = proc
        self._lines = queue.Queue()
        self._reader = threading.Thread(
            target=self._read_loop,
            args=(proc, self._lines),
            name="bornoflow-daemon-reader",
            daemon=True,
        )
        self._reader.start()
        return True

    @staticmethod
    def _read_loop(proc: subprocess.Popen[str], out_q: queue.Queue[str | None]) -> None:
        stdout = proc.stdout
        if stdout is None:
            out_q.put(None)
            return
        try:
            for line in stdout:
                out_q.put(line)
        except (OSError, ValueError):
            pass
        finally:
            out_q.put(None)

    def _stop_locked(self) -> None:
        proc = self._proc
        reader = self._reader
        self._proc = None
        self._reader = None
        if proc is None:
            return
        try:
            if proc.stdin:
                proc.stdin.close()
        except OSError:
            pass
        try:
            proc.terminate()
            proc.wait(timeout=0.5)
        except Exception:
            try:
                proc.kill()
                proc.wait(timeout=0.5)
            except Exception:
                pass
        if reader is not None and reader.is_alive():
            reader.join(timeout=0.3)
        try:
            if proc.stdout:
                proc.stdout.close()
        except OSError:
            pass

    def _drain_stale_locked(self) -> None:
        while True:
            try:
                self._lines.get_nowait()
            except queue.Empty:
                break

    def request(self, payload: dict[str, Any], timeout_s: float | None = None) -> dict[str, Any] | None:
        """Send one NDJSON command and wait up to `timeout_s` for its response.

        Returns `None` on timeout, crash, or IPC failure (auto-restarts on next call).
        """
        wait_s = self.timeout_s if timeout_s is None else timeout_s
        encoded = json.dumps(payload, ensure_ascii=False) + "\n"

        with self._lock:
            for attempt in range(2):
                if not self._start_locked():
                    return None
                proc = self._proc
                if proc is None or proc.stdin is None:
                    return None
                self._drain_stale_locked()
                try:
                    proc.stdin.write(encoded)
                    proc.stdin.flush()
                except OSError:
                    self._stop_locked()
                    if attempt == 0:
                        self._last_start_attempt = 0.0  # allow one immediate restart
                        continue
                    return None

                try:
                    line = self._lines.get(timeout=wait_s)
                except queue.Empty:
                    # Timeout: never stall typing; kill & let next call restart cleanly.
                    self._stop_locked()
                    return None

                if line is None:
                    self._stop_locked()
                    if attempt == 0:
                        self._last_start_attempt = 0.0
                        continue
                    return None

                try:
                    resp = json.loads(line)
                except json.JSONDecodeError:
                    return None
                if isinstance(resp, dict) and resp.get("ok"):
                    return resp
                return resp if isinstance(resp, dict) else None
        return None

    def ping(self) -> bool:
        resp = self.request({"cmd": "ping"}, timeout_s=0.5)
        return bool(resp and resp.get("ok"))

    def suggest(
        self,
        text: str,
        prev_word: str | None = None,
        limit: int = 5,
    ) -> list[dict[str, Any]]:
        resp = self.request(
            {
                "cmd": "suggest",
                "input": text,
                "prev": prev_word,
                "limit": limit,
            }
        )
        if not resp or not resp.get("ok"):
            return []
        cands = resp.get("candidates")
        return cands if isinstance(cands, list) else []

    def predict_next(self, prev_word: str, limit: int = 5) -> list[dict[str, Any]]:
        resp = self.request(
            {
                "cmd": "predict_next",
                "prev": prev_word,
                "limit": limit,
            }
        )
        if not resp or not resp.get("ok"):
            return []
        preds = resp.get("predictions")
        return preds if isinstance(preds, list) else []

    def commit(self, roman: str, bangla: str, prev_word: str | None = None) -> bool:
        resp = self.request(
            {
                "cmd": "commit",
                "roman": roman,
                "bangla": bangla,
                "prev": prev_word,
            }
        )
        return bool(resp and resp.get("ok"))

    def get_config(self) -> dict[str, Any] | None:
        resp = self.request({"cmd": "get_config"})
        if resp and resp.get("ok") and isinstance(resp.get("config"), dict):
            return resp["config"]
        return None

    def save_config(self, config: dict[str, Any]) -> dict[str, Any] | None:
        resp = self.request({"cmd": "save_config", "config": config})
        if resp and resp.get("ok") and isinstance(resp.get("config"), dict):
            return resp["config"]
        return None

    def list_snippets(self) -> list[dict[str, Any]]:
        resp = self.request({"cmd": "list_snippets"})
        if resp and resp.get("ok") and isinstance(resp.get("snippets"), list):
            return resp["snippets"]
        return []

    def upsert_snippet(self, trigger: str, expansion: str) -> bool:
        resp = self.request(
            {"cmd": "upsert_snippet", "trigger": trigger, "expansion": expansion}
        )
        return bool(resp and resp.get("ok"))

    def delete_snippet(self, trigger: str) -> bool:
        resp = self.request({"cmd": "delete_snippet", "trigger": trigger})
        return bool(resp and resp.get("ok") and resp.get("removed"))

    def list_learned_words(self, limit: int = 100) -> list[dict[str, Any]]:
        resp = self.request({"cmd": "list_learned_words", "limit": limit})
        if resp and resp.get("ok") and isinstance(resp.get("words"), list):
            return resp["words"]
        return []

    def delete_learned_word(self, roman: str, bangla: str) -> bool:
        resp = self.request(
            {"cmd": "delete_learned_word", "roman": roman, "bangla": bangla}
        )
        return bool(resp and resp.get("ok") and resp.get("removed"))

    def close(self) -> None:
        with self._lock:
            self._stop_locked()

    def __enter__(self) -> DaemonClient:
        return self

    def __exit__(self, *_exc: object) -> None:
        self.close()
