#!/usr/bin/env python3
"""Retry one documented SubQ conversation deletion from a private ID file."""

from __future__ import annotations

import json
import os
import re
import stat
import sys
from pathlib import Path
from urllib.error import HTTPError, URLError
from urllib.request import HTTPRedirectHandler, Request, build_opener

BASE_URL = "https://api.subq.ai/v1"
SAFE_CODES = {
    "access_denied",
    "conversation_not_found",
    "org_suspended",
    "zero_data_retention",
}


def safe_code(body: bytes) -> str:
    try:
        value = json.loads(body)
    except (UnicodeDecodeError, json.JSONDecodeError):
        return "unparsed_error"
    code = value.get("error", {}).get("code") if isinstance(value, dict) else None
    return code if isinstance(code, str) and code in SAFE_CODES else "other_provider_code"


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, request, response, code, message, headers, new_url):
        return None


def main() -> int:
    key = os.environ.get("SUBQ_API_KEY")
    id_path = os.environ.get("NORTE_SUBQ_CONTEXT_CLEANUP_ID_FILE")
    if not key or not id_path:
        print('{"classification":"missing_required_environment"}')
        return 2

    path = Path(id_path)
    try:
        mode = stat.S_IMODE(path.stat().st_mode)
        conversation_id = path.read_text(encoding="utf-8").strip()
    except OSError:
        print('{"classification":"cleanup_id_file_unavailable"}')
        return 2
    if mode & 0o077 or not re.fullmatch(r"conv_[A-Za-z0-9_-]+", conversation_id):
        print('{"classification":"cleanup_id_file_rejected"}')
        return 2

    request = Request(
        f"{BASE_URL}/conversations/{conversation_id}",
        headers={"Authorization": f"Bearer {key}", "Accept": "application/json"},
        method="DELETE",
    )
    try:
        opener = build_opener(NoRedirect)
        with opener.open(request, timeout=30) as response:
            payload = json.loads(response.read())
            deleted = isinstance(payload, dict) and payload.get("deleted") is True
            print(
                json.dumps(
                    {
                        "http_status": response.status,
                        "deleted": deleted,
                        "classification": "verified" if deleted else "unexpected_success_body",
                    }
                )
            )
            if deleted:
                path.unlink()
                return 0
            return 1
    except HTTPError as error:
        body = error.read(16_384)
        code = safe_code(body)
        print(
            json.dumps(
                {
                    "http_status": error.code,
                    "provider_code": code,
                    "classification": "already_absent" if code == "conversation_not_found" else "delete_rejected",
                }
            )
        )
        if error.code == 404 and code == "conversation_not_found":
            path.unlink()
            return 0
        return 1
    except (TimeoutError, URLError):
        print('{"classification":"transport_error","cleanup_id_retained":true}')
        return 1


if __name__ == "__main__":
    sys.exit(main())
