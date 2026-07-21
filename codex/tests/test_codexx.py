from __future__ import annotations

import importlib.machinery
import importlib.util
import json
import os
import sqlite3
import sys
import tempfile
import unittest
from datetime import datetime
from pathlib import Path


SCRIPT_PATH = Path(__file__).resolve().parents[1] / "codexx"
LOADER = importlib.machinery.SourceFileLoader("codexx_under_test", str(SCRIPT_PATH))
SPEC = importlib.util.spec_from_loader(LOADER.name, LOADER)
assert SPEC is not None
codexx = importlib.util.module_from_spec(SPEC)
sys.modules[LOADER.name] = codexx
LOADER.exec_module(codexx)


def epoch_ms(value: str) -> int:
    return int(datetime.fromisoformat(value.replace("Z", "+00:00")).timestamp() * 1000)


class CodexxHistoryTest(unittest.TestCase):
    def setUp(self) -> None:
        self.temp_dir = tempfile.TemporaryDirectory()
        self.root = Path(self.temp_dir.name)
        self.codex_home = self.root / ".codex"
        self.switch_home = self.root / ".codex-switch" / "codex"
        self.codex_home.mkdir(parents=True)
        self.switch_home.mkdir(parents=True)

        codexx.CODEX_HOME = self.codex_home
        codexx.SWITCH_HOME = self.switch_home
        codexx.STATE_DB_FILE = self.codex_home / "state_5.sqlite"
        codexx.HISTORY_PROVIDER_BACKUP_FILE = (
            self.codex_home / "state_5.sqlite.bak-provider-sync-latest"
        )
        codexx.HISTORY_TIME_BACKUP_FILE = (
            self.codex_home / "state_5.sqlite.bak-time-repair-latest"
        )
        codexx.HISTORY_PROVIDER_ORIGIN_FILE = self.switch_home / "history-provider-origin.json"

        connection = sqlite3.connect(codexx.STATE_DB_FILE)
        connection.execute(
            """
            create table threads (
                id text primary key,
                rollout_path text not null,
                source text not null,
                model_provider text not null,
                created_at integer not null,
                updated_at integer not null,
                created_at_ms integer,
                updated_at_ms integer,
                recency_at integer not null default 0,
                recency_at_ms integer not null default 0,
                model text,
                reasoning_effort text
            )
            """
        )
        connection.commit()
        connection.close()

    def tearDown(self) -> None:
        self.temp_dir.cleanup()

    def add_thread(
        self,
        *,
        thread_id: str,
        source: str,
        provider: str,
        created: str = "2026-01-01T00:00:00Z",
        updated: str = "2026-01-01T00:05:00Z",
        indexed_updated: str = "2026-02-01T00:00:00Z",
    ) -> Path:
        rollout_path = self.codex_home / "sessions" / f"{thread_id}.jsonl"
        rollout_path.parent.mkdir(parents=True, exist_ok=True)
        items = [
            {
                "timestamp": created,
                "type": "session_meta",
                "payload": {
                    "id": thread_id,
                    "timestamp": created,
                    "source": source,
                    "model_provider": provider,
                    "model": "keep-model",
                    "reasoning_effort": "keep-effort",
                },
            },
            {
                "timestamp": updated,
                "type": "event_msg",
                "payload": {"type": "turn_complete"},
            },
        ]
        rollout_path.write_text(
            "".join(json.dumps(item, ensure_ascii=False) + "\n" for item in items),
            encoding="utf-8",
        )
        indexed_updated_ms = epoch_ms(indexed_updated)
        os.utime(
            rollout_path,
            ns=(indexed_updated_ms * 1_000_000, indexed_updated_ms * 1_000_000),
        )
        connection = sqlite3.connect(codexx.STATE_DB_FILE)
        connection.execute(
            """
            insert into threads (
                id, rollout_path, source, model_provider,
                created_at, updated_at, created_at_ms, updated_at_ms,
                recency_at, recency_at_ms, model, reasoning_effort
            ) values (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
            """,
            (
                thread_id,
                str(rollout_path),
                source,
                provider,
                epoch_ms(created) // 1000,
                indexed_updated_ms // 1000,
                epoch_ms(created),
                indexed_updated_ms,
                indexed_updated_ms // 1000,
                indexed_updated_ms,
                "keep-model",
                "keep-effort",
            ),
        )
        connection.commit()
        connection.close()
        return rollout_path

    def test_provider_sync_updates_only_resumable_provider_and_preserves_mtime(self) -> None:
        paths = {
            source: self.add_thread(
                thread_id=f"thread-{source}", source=source, provider="provider-a"
            )
            for source in ("vscode", "cli", "exec", "subAgent")
        }
        original_mtimes = {source: path.stat().st_mtime_ns for source, path in paths.items()}

        result = codexx.sync_history_provider("provider-b")

        self.assertEqual(result.db_rows_to_update, 3)
        self.assertEqual(result.rollout_files_to_update, 3)
        connection = sqlite3.connect(codexx.STATE_DB_FILE)
        rows = dict(connection.execute("select source, model_provider from threads"))
        models = dict(connection.execute("select source, model from threads"))
        efforts = dict(connection.execute("select source, reasoning_effort from threads"))
        connection.close()
        for source in ("vscode", "cli", "exec"):
            self.assertEqual(rows[source], "provider-b")
            first = json.loads(paths[source].read_text(encoding="utf-8").splitlines()[0])
            self.assertEqual(first["payload"]["model_provider"], "provider-b")
            self.assertEqual(first["payload"]["model"], "keep-model")
            self.assertEqual(first["payload"]["reasoning_effort"], "keep-effort")
            self.assertEqual(paths[source].stat().st_mtime_ns, original_mtimes[source])
        self.assertEqual(rows["subAgent"], "provider-a")
        self.assertEqual(models["vscode"], "keep-model")
        self.assertEqual(efforts["vscode"], "keep-effort")
        self.assertTrue(codexx.HISTORY_PROVIDER_BACKUP_FILE.exists())
        origins = json.loads(codexx.HISTORY_PROVIDER_ORIGIN_FILE.read_text(encoding="utf-8"))
        self.assertEqual(origins["threads"]["thread-cli"]["provider"], "provider-a")

    def test_timestamp_repair_uses_rollout_event_time(self) -> None:
        path = self.add_thread(
            thread_id="thread-time",
            source="cli",
            provider="provider-a",
            created="2026-01-01T00:00:00Z",
            updated="2026-01-01T00:05:00Z",
            indexed_updated="2026-03-01T00:00:00Z",
        )

        result = codexx.repair_history_timestamps()

        expected_created_ms = epoch_ms("2026-01-01T00:00:00Z")
        expected_updated_ms = epoch_ms("2026-01-01T00:05:00Z")
        self.assertEqual(result.rollout_files_to_update, 1)
        self.assertEqual(result.db_rows_to_update, 1)
        self.assertLessEqual(abs(path.stat().st_mtime_ns // 1_000_000 - expected_updated_ms), 1)
        connection = sqlite3.connect(codexx.STATE_DB_FILE)
        row = connection.execute(
            "select created_at_ms, updated_at_ms from threads where id = ?",
            ("thread-time",),
        ).fetchone()
        connection.close()
        self.assertEqual(row, (expected_created_ms, expected_updated_ms))
        self.assertTrue(codexx.HISTORY_TIME_BACKUP_FILE.exists())

    def test_provider_sync_skips_rollout_when_database_already_matches(self) -> None:
        path = self.add_thread(
            thread_id="thread-current", source="cli", provider="provider-b"
        )
        path.write_text("not valid jsonl\n", encoding="utf-8")

        result = codexx.sync_history_provider("provider-b")

        self.assertEqual(result.db_rows_to_update, 0)
        self.assertEqual(result.rollout_files_to_update, 0)
        self.assertEqual(path.read_text(encoding="utf-8"), "not valid jsonl\n")

    def test_history_defaults_show_global_non_interactive_threads(self) -> None:
        dry_run, args = codexx.normalize_history_args([])
        self.assertFalse(dry_run)
        self.assertEqual(
            args,
            ["resume", "--include-non-interactive", "--all"],
        )
        self.assertEqual(
            codexx.apply_resume_defaults(["resume", "thread-id"]),
            ["resume", "--all", "--include-non-interactive", "thread-id"],
        )


if __name__ == "__main__":
    unittest.main()
