#!/usr/bin/env python3
"""Offline ForceCraft metadata migration/verification tool.

This does not change the running server. It converts a existing state.json into
a normalized SQLite schema and back, verifies canonical equality, and can
benchmark the layout. It is the schema/validation step before the Rust server
switches its authoritative store.

Usage:
  scripts/metadata-sqlite.py export   --state state.json --db metadata.db
  scripts/metadata-sqlite.py import   --db metadata.db --state state.json
  scripts/metadata-sqlite.py verify   --state state.json --db metadata.db
  scripts/metadata-sqlite.py bench    --files 10000

Only Python's standard library is used.
"""

import argparse
import json
import os
import sqlite3
import sys
import tempfile
import time

# Top-level collections stored as one row per entity.
ENTITY_TABLES = {
    "clients": ("clients", True),
    "users": ("users", True),
    "passwords": ("passwords", True),
    "labels": ("labels", True),
    "jobs": ("jobs", True),
    "fixes": ("fixes", True),
    "branches": ("branches", True),
    "label_specs": ("label_specs", True),
    "user_specs": ("user_specs", True),
    "groups": ("groups", True),
    "depots": ("depots", True),
    "streams": ("streams", True),
    "servers": ("servers", True),
    "repos": ("repos", True),
    "resolves": ("resolves", True),
    "credits": ("credits", True),
    "archived_clients": ("archived_clients", True),
    "archived_labels": ("archived_labels", True),
    "archived_streams": ("archived_streams", True),
    "label_revs": ("label_revs", True),
    "attributes": ("attributes", True),
}

SCHEMA = """
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE files (
    depot TEXT PRIMARY KEY,
    head_rev INTEGER NOT NULL,
    head_action TEXT NOT NULL,
    head_type TEXT NOT NULL,
    content_id TEXT NOT NULL,
    content_size INTEGER NOT NULL,
    content_digest TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE revisions (
    depot TEXT NOT NULL,
    rev INTEGER NOT NULL,
    change INTEGER NOT NULL,
    action TEXT NOT NULL,
    content_id TEXT NOT NULL,
    content_size INTEGER NOT NULL,
    content_digest TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (depot, rev)
);
CREATE TABLE changes (
    number INTEGER PRIMARY KEY,
    user TEXT NOT NULL,
    client TEXT NOT NULL,
    status TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE opened (
    local TEXT PRIMARY KEY,
    depot TEXT NOT NULL,
    client TEXT NOT NULL,
    action TEXT NOT NULL,
    change INTEGER NOT NULL,
    locked INTEGER NOT NULL,
    file_type TEXT NOT NULL,
    body TEXT NOT NULL
);
CREATE TABLE have (
    client TEXT NOT NULL,
    depot TEXT NOT NULL,
    local TEXT NOT NULL,
    rev INTEGER NOT NULL,
    PRIMARY KEY (client, depot)
);
CREATE TABLE entities (
    kind TEXT NOT NULL,
    id TEXT NOT NULL,
    body TEXT NOT NULL,
    PRIMARY KEY (kind, id)
);
CREATE INDEX files_depot ON files(depot);
CREATE INDEX revisions_depot_rev ON revisions(depot, rev);
CREATE INDEX opened_client ON opened(client);
CREATE INDEX opened_depot ON opened(depot);
CREATE INDEX have_client ON have(client);
CREATE INDEX changes_client ON changes(client);
CREATE INDEX changes_user ON changes(user);
"""


def canon(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":"))


def load_state(path):
    with open(path, "r", encoding="utf-8") as fh:
        return json.load(fh)


def export_state(state, db_path):
    if os.path.exists(db_path):
        os.unlink(db_path)
    conn = sqlite3.connect(db_path)
    conn.executescript(SCHEMA)
    with conn:
        handled = set()
        for field, (table, _is_map) in ENTITY_TABLES.items():
            value = state.get(field)
            handled.add(field)
            if isinstance(value, dict):
                for key, record in value.items():
                    conn.execute(
                        "INSERT INTO entities(kind,id,body) VALUES(?,?,?)",
                        (table, str(key), canon(record)),
                    )
        files = state.get("files", {})
        handled.add("files")
        for depot, record in files.items():
            body = dict(record)
            revisions = body.pop("revisions", [])
            conn.execute(
                "INSERT INTO files(depot,head_rev,head_action,head_type,content_id,content_size,content_digest,body)"
                " VALUES(?,?,?,?,?,?,?,?)",
                (
                    depot,
                    int(record.get("head_rev", 0)),
                    record.get("head_action", ""),
                    record.get("head_type", ""),
                    record.get("content_id", ""),
                    int(record.get("content_size", 0)),
                    record.get("content_digest", ""),
                    canon(body),
                ),
            )
            for revision in revisions:
                rbody = dict(revision)
                conn.execute(
                    "INSERT INTO revisions(depot,rev,change,action,content_id,content_size,content_digest,body)"
                    " VALUES(?,?,?,?,?,?,?,?)",
                    (
                        depot,
                        int(revision.get("rev", 0)),
                        int(revision.get("change", 0)),
                        revision.get("action", ""),
                        revision.get("content_id", ""),
                        int(revision.get("content_size", 0)),
                        revision.get("content_digest", ""),
                        canon(rbody),
                    ),
                )
        changes = state.get("changes", {})
        handled.add("changes")
        for number, record in changes.items():
            conn.execute(
                "INSERT INTO changes(number,user,client,status,body) VALUES(?,?,?,?,?)",
                (
                    int(number),
                    record.get("user", ""),
                    record.get("client", ""),
                    record.get("status", ""),
                    canon(record),
                ),
            )
        opened = state.get("opened", {})
        handled.add("opened")
        for local, record in opened.items():
            conn.execute(
                "INSERT INTO opened(local,depot,client,action,change,locked,file_type,body)"
                " VALUES(?,?,?,?,?,?,?,?)",
                (
                    local,
                    record.get("depot_file", ""),
                    record.get("client", ""),
                    record.get("action", ""),
                    int(record.get("change", 0)),
                    1 if record.get("locked", False) else 0,
                    record.get("file_type", ""),
                    canon(record),
                ),
            )
        have = state.get("have", {})
        have_rev = state.get("have_rev", {})
        handled.add("have")
        handled.add("have_rev")
        for key, local in have.items():
            client, _, depot = key.partition("\x01")
            conn.execute(
                "INSERT INTO have(client,depot,local,rev) VALUES(?,?,?,?)",
                (client, depot, local, int(have_rev.get(key, 0))),
            )
        for key, value in state.items():
            if key in handled or key in ENTITY_TABLES:
                continue
            conn.execute(
                "INSERT INTO meta(key,value) VALUES(?,?)", (key, canon(value))
            )
    conn.close()


def import_state(db_path):
    conn = sqlite3.connect(db_path)
    conn.row_factory = sqlite3.Row
    state = {}
    for row in conn.execute("SELECT key,value FROM meta"):
        state[row["key"]] = json.loads(row["value"])
    entities = {}
    for row in conn.execute("SELECT kind,id,body FROM entities"):
        entities.setdefault(row["kind"], {})[row["id"]] = json.loads(row["body"])
    for field, (table, _is_map) in ENTITY_TABLES.items():
        state[field] = entities.get(table, {})
    files = {}
    for row in conn.execute("SELECT * FROM files"):
        record = json.loads(row["body"])
        record["revisions"] = []
        files[row["depot"]] = record
    for row in conn.execute("SELECT * FROM revisions ORDER BY depot, rev"):
        record = json.loads(row["body"])
        files.setdefault(row["depot"], {})["revisions"].append(record)
    state["files"] = files
    changes = {}
    for row in conn.execute("SELECT * FROM changes"):
        changes[str(row["number"])] = json.loads(row["body"])
    state["changes"] = changes
    opened = {}
    for row in conn.execute("SELECT * FROM opened"):
        opened[row["local"]] = json.loads(row["body"])
    state["opened"] = opened
    have = {}
    have_rev = {}
    for row in conn.execute("SELECT * FROM have"):
        key = f'{row["client"]}\x01{row["depot"]}'
        have[key] = row["local"]
        have_rev[key] = int(row["rev"])
    state["have"] = have
    state["have_rev"] = have_rev
    conn.close()
    return state


def verify(state_path, db_path):
    original = load_state(state_path)
    restored = import_state(db_path)
    if canon(original) == canon(restored):
        return True
    # Show the first differing top-level key for diagnosis.
    for key in sorted(set(original) | set(restored)):
        if canon(original.get(key)) != canon(restored.get(key)):
            print(f"mismatch: {key}", file=sys.stderr)
            break
    return False


def synthetic_state(count):
    state = {
        "clients": {"ws": "Client:\\tws\\n"},
        "files": {},
        "changes": {"1": {"number": 1, "user": "u", "client": "ws", "status": "submitted", "description": "x"}},
        "opened": {},
        "have": {},
        "have_rev": {},
        "next_change": 2,
        "typemap": "binary //depot/....png",
    }
    for index in range(count):
        depot = f"//depot/dir{index % 100}/file{index}.bin"
        state["files"][depot] = {
            "head_rev": 1,
            "head_action": "add",
            "head_type": "binary",
            "head_time": 1,
            "head_change": 1,
            "head_mod_time": 1,
            "client_file": "",
            "content_id": "a" * 64,
            "content_size": 1024,
            "content_digest": "B" * 32,
            "revisions": [
                {
                    "rev": 1,
                    "action": "add",
                    "change": 1,
                    "time": 1,
                    "content_id": "a" * 64,
                    "content_size": 1024,
                    "content_digest": "B" * 32,
                }
            ],
        }
    return state


def bench(count):
    state = synthetic_state(count)
    with tempfile.TemporaryDirectory(prefix="fc-meta-bench-") as tmp:
        json_path = os.path.join(tmp, "state.json")
        db_path = os.path.join(tmp, "metadata.db")
        t0 = time.perf_counter()
        with open(json_path, "w", encoding="utf-8") as fh:
            json.dump(state, fh)
        t1 = time.perf_counter()
        export_state(state, db_path)
        t2 = time.perf_counter()
        loaded = load_state(json_path)
        t3 = time.perf_counter()
        restored = import_state(db_path)
        t4 = time.perf_counter()
        assert canon(state) == canon(loaded) == canon(restored)
        print(f"files:             {count}")
        print(f"state.json bytes:  {os.path.getsize(json_path)}")
        print(f"metadata.db bytes: {os.path.getsize(db_path)}")
        print(f"json dump:         {t1 - t0:.3f}s")
        print(f"sqlite export:     {t2 - t1:.3f}s")
        print(f"json load:         {t3 - t2:.3f}s")
        print(f"sqlite import:     {t4 - t3:.3f}s")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    for name in ("export", "import", "verify"):
        cmd = sub.add_parser(name)
        cmd.add_argument("--state", required=True)
        cmd.add_argument("--db", required=True)
    bench_cmd = sub.add_parser("bench")
    bench_cmd.add_argument("--files", type=int, default=10000)
    args = parser.parse_args()

    if args.command == "export":
        export_state(load_state(args.state), args.db)
    elif args.command == "import":
        with open(args.state, "w", encoding="utf-8") as fh:
            json.dump(import_state(args.db), fh, indent=2, sort_keys=True)
    elif args.command == "verify":
        ok = verify(args.state, args.db)
        print("round-trip verified" if ok else "round-trip mismatch")
        return 0 if ok else 1
    elif args.command == "bench":
        bench(args.files)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
