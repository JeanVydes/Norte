#!/usr/bin/env python3
"""Independent, sanitized SubQ Files and Decisions probes."""

import http.client
import json
import ssl
from pathlib import Path

ORIGIN = "api.subq.ai"
SECRET_FILE = Path("/home/jean/.config/norte-code/secrets.json")
BODY_LIMIT = 1_000_000


def main() -> None:
    token = json.loads(SECRET_FILE.read_text(encoding="utf-8")).get("subq")
    if not isinstance(token, str) or not token:
        raise RuntimeError("SubQ credential unavailable")
    headers = {"Authorization": f"Bearer {token}", "Accept": "application/json"}
    connection = http.client.HTTPSConnection(
        ORIGIN, context=ssl.create_default_context(), timeout=90
    )
    file_id = None
    try:
        systemone = {
            "model": "subq-snap-1.3",
            "state": "The recorded color is BLUE.",
            "questions": {
                "color": {
                    "type": "choice",
                    "instructions": "Choose the matching color.",
                    "criteria": {"blue": "The color is blue", "red": "The color is red"},
                }
            },
        }
        connection.request(
            "POST",
            "/v1/systemone",
            body=json.dumps(systemone, separators=(",", ":")),
            headers={**headers, "Content-Type": "application/json"},
        )
        response = connection.getresponse()
        result = json.loads(response.read(BODY_LIMIT))
        answer = result.get("answers", {}).get("color", {}) if isinstance(result, dict) else {}
        print(
            json.dumps(
                {
                    "probe": "systemone-raw-choice",
                    "status": response.status,
                    "answer_type": answer.get("type"),
                    "selected": answer.get("choice"),
                    "probability_keys": sorted(answer.get("probabilities", {})),
                    "usage": result.get("usage") if isinstance(result, dict) else None,
                },
                sort_keys=True,
            )
        )

        boundary = "----NorteRawFileProbe20261211"
        multipart = (
            f"--{boundary}\r\n"
            'Content-Disposition: form-data; name="purpose"\r\n\r\n'
            "assistants\r\n"
            f"--{boundary}\r\n"
            'Content-Disposition: form-data; name="file"; filename="norte-synthetic.txt"\r\n'
            "Content-Type: text/plain\r\n\r\n"
            "Norte synthetic protocol probe.\n\r\n"
            f"--{boundary}--\r\n"
        ).encode()
        connection.request(
            "POST",
            "/v1/files",
            body=multipart,
            headers={
                **headers,
                "Content-Type": f"multipart/form-data; boundary={boundary}",
            },
        )
        upload = connection.getresponse()
        uploaded = json.loads(upload.read(BODY_LIMIT))
        file_id = uploaded.get("id") if isinstance(uploaded, dict) else None
        if not isinstance(file_id, str) or not file_id.startswith("file_"):
            raise RuntimeError("SubQ synthetic file upload did not return a file id")

        connection.request(
            "GET", "/v1/files?limit=100&purpose=assistants", headers=headers
        )
        listed_response = connection.getresponse()
        listed = json.loads(listed_response.read(BODY_LIMIT))
        entries = listed.get("data", []) if isinstance(listed, dict) else []
        visible = any(isinstance(item, dict) and item.get("id") == file_id for item in entries)

        connection.request("GET", f"/v1/files/{file_id}", headers=headers)
        retrieved_response = connection.getresponse()
        retrieved = json.loads(retrieved_response.read(BODY_LIMIT))

        connection.request("DELETE", f"/v1/files/{file_id}", headers=headers)
        deleted_response = connection.getresponse()
        deleted = json.loads(deleted_response.read(BODY_LIMIT))
        if deleted_response.status != 200 or deleted.get("deleted") is not True:
            raise RuntimeError("SubQ synthetic file cleanup was not confirmed")
        file_id = None  # The owned resource has been deleted successfully.

        print(
            json.dumps(
                {
                    "probe": "files-raw-lifecycle",
                    "upload_status": upload.status,
                    "purpose": uploaded.get("purpose"),
                    "bytes": uploaded.get("bytes"),
                    "state": uploaded.get("status"),
                    "list_status": listed_response.status,
                    "listed": visible,
                    "retrieve_status": retrieved_response.status,
                    "retrieved_id_matches": retrieved.get("id") == deleted.get("id"),
                    "delete_status": deleted_response.status,
                    "deleted": deleted.get("deleted") is True,
                },
                sort_keys=True,
            )
        )
    finally:
        if file_id:
            connection.request("DELETE", f"/v1/files/{file_id}", headers=headers)
            response = connection.getresponse()
            response.read(BODY_LIMIT)
        connection.close()


if __name__ == "__main__":
    main()
