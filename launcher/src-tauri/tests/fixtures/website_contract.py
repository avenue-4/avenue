"""Regenerates `website_contract.json`: what the website itself writes, for the launcher's contract tests.

Run from the repository root with the website's environment:

    website/.venv/bin/python -I launcher/src-tauri/tests/fixtures/website_contract.py

The fixture holds the fields `POST /api/v1/error-reports` accepts (`ErrorReportIn`, unknown fields refused), one
`GET /api/v1/mods` entry built by `mod_summary_json`, one `GET /api/v1/revoked` answer in the shape of the
`revoked` view, and engine release signatures made by `sign_engine_release` with a fixed test seed. Nothing here
is a secret: the seed is `07` repeated, a test key only.
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
WEBSITE = HERE.parents[3] / "website"
sys.path.insert(0, str(WEBSITE))
os.environ.setdefault("DJANGO_SETTINGS_MODULE", "avenue.settings")
os.environ.setdefault("AVENUE_DEBUG", "1")  # local development settings: no secret key is needed to import the app

import django  # noqa: E402

django.setup()  # the website's data layer is the Django ORM: set up before its modules are imported

from app.engine_updates import sign_engine_release, signed_message_for  # noqa: E402
from app.error_reports import DeleteIn, ErrorReportIn  # noqa: E402
from app.views.common import mod_summary_json  # noqa: E402

TEST_SEED = "07" * 32
BASE = "https://mods.example"


class _Request:
    """The one thing `mod_summary_json` reads from a request."""

    base_url = BASE + "/"


def _fields(model) -> dict:
    return {
        "fields": sorted(model.model_fields),
        "required": sorted(name for name, f in model.model_fields.items() if f.is_required()),
    }


def _mod_summary() -> dict:
    row = {
        "slug": "city-lens", "mod_id": "city_lens", "id": 7, "name": "City Lens", "summary": "A HUD lens.",
        "kind": "content", "format": "avenue", "type": "interface", "tags": '["ui", "hud"]', "authors": '["alice"]',
        "license": "MIT", "repo_url": "", "curation_status": "creator_published", "lifecycle_status": "active",
        "is_fork": 0, "upstream_repo_url": "", "original_author": "", "source_url": "",
        "owner_username": "alice", "owner_display_name": "Alice", "owner_verified": 0, "downloads": 3, "likes": 1,
        "icon": None, "cover": None, "featured": 0, "latest_version": "0.1.0", "latest_sha256": "ab" * 32,
        "latest_size": 1234, "latest_api": "1.0", "latest_status": "unverified",
        "created_at": "2026-12-01T10:00:00Z", "latest_uploaded_at": "2026-12-01T10:00:00Z",
        "latest_manifest_json": json.dumps({
            "dependencies": {"lib": "^1.2"}, "dependency_settings": {"lib": {"some_fix": True}},
            "conflicts": ["old_roads"], "capabilities": ["ui"],
        }),
    }
    return mod_summary_json(_Request(), row)


def _revoked() -> dict:
    # The `revoked` view's exact shape (app/views/api.py), for one withdrawn release.
    rows = [{"mod_id": "city_lens", "slug": "city-lens", "version": "0.1.0", "sha256": "cd" * 32,
             "reason": "malware", "withdrawn_at": "2026-12-02T00:00:00Z"}]
    return {"count": len(rows), "revoked": rows}


def _signatures() -> list[dict]:
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

    public = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(TEST_SEED)).public_key().public_bytes_raw().hex()
    cases = [
        {"version": "0.2.0", "target": "macos-aarch64", "sha256": "aa" * 32, "gate": {}},
        {"version": "0.3.0", "target": "windows-x86_64", "sha256": "bb" * 32, "gate": {
            "mod_api_line": "2.0", "min_launcher_version": "0.3.0",
            "breaking_changes": ["Removed legacy API", "New save format"], "required_capabilities": ["shaders"],
        }},
    ]
    out = []
    for c in cases:
        g = c["gate"]
        args = (c["version"], c["target"], c["sha256"], g.get("mod_api_line"), g.get("min_launcher_version"),
                g.get("breaking_changes"), g.get("required_capabilities"))
        out.append({**c, "seed": TEST_SEED, "public_key": public, "message": signed_message_for(*args),
                    "signature": sign_engine_release(TEST_SEED, *args)})
    return out


def main() -> None:
    fixture = {
        "error_report_in": _fields(ErrorReportIn),
        "delete_in": _fields(DeleteIn),
        "mod_summary": _mod_summary(),
        "revoked": _revoked(),
        "engine_signatures": _signatures(),
    }
    (HERE / "website_contract.json").write_text(json.dumps(fixture, indent=2, sort_keys=True) + "\n")


if __name__ == "__main__":
    main()
