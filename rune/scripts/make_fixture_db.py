"""Create a small fixture SQLite DB with all ten clipboard content types.

Used by the M5 headless gate: `CLIPBOARD_RUNE_HEADLESS=1 CLIPBOARD_RUNE_FIXTURE_DB=<path>`
makes the preview read this file instead of the user's history. Never used in a normal launch
(the app only honours the override when the headless switch is set).
"""

import argparse
import json
import os
import sqlite3

SCHEMA = """
CREATE TABLE clipboard_items (
    id TEXT PRIMARY KEY, kind TEXT NOT NULL, title TEXT NOT NULL,
    text_content TEXT, html_content TEXT, rtf_content TEXT,
    resource_path TEXT, preview_path TEXT, content_hash TEXT NOT NULL,
    source_app TEXT, icon_path TEXT, size_bytes INTEGER NOT NULL,
    created_at_ms INTEGER NOT NULL, last_used_at_ms INTEGER,
    is_favorite INTEGER NOT NULL DEFAULT 0, deleted INTEGER NOT NULL DEFAULT 0,
    deleted_at_ms INTEGER, modified_at_ms INTEGER,
    metadata_json TEXT DEFAULT '{}'
);
"""

ROWS = [
    ("text", "Plain text", "Meeting notes for tomorrow", None, None),
    ("link", "https://example.com/path", "https://example.com/path", None, None),
    ("text", "HTML fragment", "<b>bold</b> and <i>italic</i>", "<b>bold</b> and <i>italic</i>", None),
    ("text", "RTF fragment", "rich text", None, r"{\rtf1\ansi hello}"),
    ("text", "# Heading\n\n- item\n\nSome **bold** text.", "# Heading\n\n- item\n\nSome **bold** text.", None, None),
    ("text", "fn main() {\n    let x = 1;\n}", "fn main() {\n    let x = 1;\n}", None, None),
    ("text", "#2576f8", "#2576f8", None, None),
    ("image", "screenshot.png", "", None, None),
    ("file", "three files", "", None, None),
    ("file", "My Folder/", "", None, None),
]


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("path", help="where to write the fixture sqlite3 file")
    args = parser.parse_args()
    path = os.path.abspath(args.path)
    if os.path.exists(path):
        os.remove(path)
    os.makedirs(os.path.dirname(path), exist_ok=True)

    connection = sqlite3.connect(path)
    connection.execute(SCHEMA)
    now = 1_700_000_000_000
    for index, (kind, title, text, html, rtf) in enumerate(ROWS):
        metadata = None
        resource = ""
        if kind == "image":
            resource = os.path.join(os.path.dirname(path), "fixture.png")
        elif index == 8:
            metadata = json.dumps({
                "files": [
                    {"name": "a.txt", "extension": "txt", "sizeBytes": 12, "storagePath": "C:/fixture/a.txt"},
                    {"name": "b.pdf", "extension": "pdf", "sizeBytes": 34, "storagePath": "C:/fixture/b.pdf"},
                    {"name": "c.png", "extension": "png", "sizeBytes": 56, "storagePath": "C:/fixture/c.png"},
                ]
            })
        elif index == 9:
            metadata = json.dumps({"files": [{"originalPath": "C:/Users/me/My Folder/"}]})
        connection.execute(
            "INSERT INTO clipboard_items "
            "(id, kind, title, text_content, html_content, rtf_content, resource_path, "
            "content_hash, source_app, size_bytes, created_at_ms, last_used_at_ms, metadata_json) "
            "VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            (
                f"fixture-{index}", kind, title, text, html, rtf, resource,
                f"hash-{index}", "fixture", len(text or ""), now + index, now + index, metadata,
            ),
        )
    connection.commit()
    connection.close()
    print(f"wrote {len(ROWS)} rows to {path}")


if __name__ == "__main__":
    main()
