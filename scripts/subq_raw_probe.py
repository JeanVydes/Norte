#!/usr/bin/env python3
"""Independent, sanitized SubQ protocol probes; reads the local credential."""

import http.client
import json
import ssl
from pathlib import Path

ORIGIN = "api.subq.ai"
SECRET_FILE = Path("/home/jean/.config/norte-code/secrets.json")
MAX_RESPONSE_BYTES = 1_000_000


def credential() -> str:
    value = json.loads(SECRET_FILE.read_text(encoding="utf-8")).get("subq")
    if not isinstance(value, str) or not value:
        raise RuntimeError("SubQ credential unavailable")
    return value


def probe(
    case: str,
    path: str,
    body: dict[str, object],
    headers: dict[str, str],
    *,
    cleanup_conversation: bool = False,
) -> None:
    connection = http.client.HTTPSConnection(
        ORIGIN, context=ssl.create_default_context(), timeout=90
    )
    try:
        encoded = json.dumps(body, separators=(",", ":"))
        connection.request("POST", path, body=encoded, headers=headers)
        response = connection.getresponse()
        payload = json.loads(response.read(MAX_RESPONSE_BYTES))
        deletion_status = None
        conversation_id = None
        conversation_items_count = None
        if isinstance(payload, dict) and isinstance(payload.get("conversation"), dict):
            candidate = payload["conversation"].get("id")
            if (
                isinstance(candidate, str)
                and candidate.startswith("conv_")
                and len(candidate) < 160
            ):
                conversation_id = candidate
        if cleanup_conversation and conversation_id is not None:
            connection.request(
                "GET",
                f"/v1/conversations/{conversation_id}/items",
                headers={"Authorization": headers["Authorization"]},
            )
            listed = connection.getresponse()
            item_payload = json.loads(listed.read(MAX_RESPONSE_BYTES))
            items = item_payload.get("data", []) if isinstance(item_payload, dict) else []
            conversation_items_count = len(items) if isinstance(items, list) else None
            connection.request(
                "DELETE",
                f"/v1/conversations/{conversation_id}",
                headers={"Authorization": headers["Authorization"]},
            )
            deleted = connection.getresponse()
            deleted.read(MAX_RESPONSE_BYTES)
            deletion_status = deleted.status
        print(
            json.dumps(
                {
                    "origin": ORIGIN,
                    "case": case,
                    "path": path,
                    "status": response.status,
                    "keys": sorted(payload) if isinstance(payload, dict) else [],
                    "error_type": payload.get("error", {}).get("type")
                    if isinstance(payload, dict)
                    and isinstance(payload.get("error"), dict)
                    else None,
                    "error_code": payload.get("error", {}).get("code")
                    if isinstance(payload, dict)
                    and isinstance(payload.get("error"), dict)
                    else None,
                    "finish_reason": payload.get("choices", [{}])[0].get(
                        "finish_reason"
                    )
                    if isinstance(payload, dict) and payload.get("choices")
                    else None,
                    "response_status": payload.get("status")
                    if isinstance(payload, dict)
                    else None,
                    "has_response_id": isinstance(payload, dict)
                    and isinstance(payload.get("id"), str),
                    "conversation_type": type(payload.get("conversation")).__name__
                    if isinstance(payload, dict) and "conversation" in payload
                    else "absent",
                    "conversation_id_present": bool(conversation_id),
                    "conversation_cleanup_status": deletion_status,
                    "conversation_items_count": conversation_items_count,
                    "usage": payload.get("usage")
                    if isinstance(payload, dict)
                    else None,
                },
                sort_keys=True,
            )
        )
    finally:
        connection.close()


def probe_streaming_response(token: str) -> None:
    connection = http.client.HTTPSConnection(
        ORIGIN, context=ssl.create_default_context(), timeout=90
    )
    conversation_id = None
    status = None
    usage = None
    terminal = None
    try:
        body = {
            "model": "subq-savant-1.4",
            "input": "Reply with exactly the word BLUE.",
            "max_output_tokens": 256,
            "reasoning": {"effort": "low"},
            "store": False,
            "stream": True,
        }
        connection.request(
            "POST",
            "/v1/responses",
            body=json.dumps(body, separators=(",", ":")),
            headers={
                "Authorization": f"Bearer {token}",
                "Content-Type": "application/json",
                "Accept": "text/event-stream",
            },
        )
        response = connection.getresponse()
        status = response.status
        for line in response:
            if not line.startswith(b"data: "):
                continue
            try:
                event = json.loads(line[6:])
            except (json.JSONDecodeError, UnicodeDecodeError):
                continue
            if not isinstance(event, dict):
                continue
            event_type = event.get("type")
            if event_type in {"response.completed", "response.incomplete", "response.failed"}:
                terminal = event_type
            envelope = event.get("response")
            if not isinstance(envelope, dict):
                continue
            if isinstance(envelope.get("usage"), dict):
                usage = envelope["usage"]
            conversation = envelope.get("conversation")
            candidate = conversation.get("id") if isinstance(conversation, dict) else None
            if isinstance(candidate, str) and candidate.startswith("conv_") and len(candidate) < 160:
                conversation_id = candidate

        item_count = None
        deletion_status = None
        conversation_found = bool(conversation_id)
        if conversation_id:
            headers = {"Authorization": f"Bearer {token}"}
            connection.request(
                "GET", f"/v1/conversations/{conversation_id}/items", headers=headers
            )
            listed = connection.getresponse()
            page = json.loads(listed.read(MAX_RESPONSE_BYTES))
            items = page.get("data", []) if isinstance(page, dict) else []
            item_count = len(items) if isinstance(items, list) else None
            connection.request(
                "DELETE", f"/v1/conversations/{conversation_id}", headers=headers
            )
            deleted = connection.getresponse()
            deleted.read(MAX_RESPONSE_BYTES)
            deletion_status = deleted.status
            if deletion_status != 200:
                raise RuntimeError("SubQ streaming conversation cleanup was not confirmed")
            conversation_id = None
        print(
            json.dumps(
                {
                    "case": "responses-stream-store-false",
                    "path": "/v1/responses",
                    "status": status,
                    "terminal_event": terminal,
                    "conversation_id_in_stream": conversation_found,
                    "conversation_items_count": item_count,
                    "conversation_cleanup_status": deletion_status,
                    "usage": usage,
                },
                sort_keys=True,
            )
        )
    finally:
        if conversation_id:
            connection.request(
                "DELETE",
                f"/v1/conversations/{conversation_id}",
                headers={"Authorization": f"Bearer {token}"},
            )
            cleanup = connection.getresponse()
            cleanup.read(MAX_RESPONSE_BYTES)
        connection.close()


def probe_models(token: str) -> None:
    connection = http.client.HTTPSConnection(
        ORIGIN, context=ssl.create_default_context(), timeout=60
    )
    try:
        connection.request(
            "GET",
            "/v1/models",
            headers={"Authorization": f"Bearer {token}", "Accept": "application/json"},
        )
        response = connection.getresponse()
        payload = json.loads(response.read(MAX_RESPONSE_BYTES))
        records = payload.get("data", []) if isinstance(payload, dict) else []
        model_ids = sorted(
            item["id"]
            for item in records
            if isinstance(item, dict)
            and isinstance(item.get("id"), str)
            and (item["id"].startswith("subq-savant-") or item["id"].startswith("subq-snap-"))
        )
        print(
            json.dumps(
                {"case": "models-list", "path": "/v1/models", "status": response.status, "subq_model_ids": model_ids},
                sort_keys=True,
            )
        )
    finally:
        connection.close()


def main() -> None:
    token = credential()
    probe_models(token)
    probe_streaming_response(token)
    probe(
        "chat-valid",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [{"role": "user", "content": "Reply exactly BLUE."}],
            "reasoning_effort": "low",
            "max_tokens": 1024,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "anthropic-messages-candidate",
        "/v1/messages",
        {
            "model": "subq-savant-1.4",
            "max_tokens": 128,
            "messages": [{"role": "user", "content": "Reply exactly BLUE."}],
        },
        {
            "x-api-key": token,
            "anthropic-version": "2023-06-01",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "chat-temperature-zero",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [{"role": "user", "content": "Reply BLUE."}],
            "temperature": 0,
            "max_tokens": 32,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "chat-reasoning-disabled",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [{"role": "user", "content": "Reply BLUE."}],
            "reasoning_effort": "none",
            "max_tokens": 32,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "chat-max-completion-tokens-only",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [{"role": "user", "content": "Reply BLUE."}],
            "max_completion_tokens": 32,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "responses-stateless-store-false",
        "/v1/responses",
        {
            "model": "subq-savant-1.4",
            "input": "Reply with exactly the word BLUE.",
            "max_output_tokens": 256,
            "reasoning": {"effort": "low"},
            "store": False,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
        cleanup_conversation=True,
    )
    probe(
        "responses-reasoning-disabled",
        "/v1/responses",
        {
            "model": "subq-savant-1.4",
            "input": "Reply BLUE.",
            "reasoning": {"effort": "none"},
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "chat-max-tokens-16",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [
                {
                    "role": "user",
                    "content": "Write a detailed 100-word explanation of the color blue.",
                }
            ],
            "reasoning_effort": "low",
            "max_tokens": 16,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "chat-max-completion-tokens-16",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [
                {
                    "role": "user",
                    "content": "Write a detailed 100-word explanation of the color blue.",
                }
            ],
            "reasoning_effort": "low",
            "max_completion_tokens": 16,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )
    probe(
        "chat-conflicting-token-fields",
        "/v1/chat/completions",
        {
            "model": "subq-savant-1.4",
            "messages": [
                {
                    "role": "user",
                    "content": "Write a detailed 100-word explanation of the color blue.",
                }
            ],
            "reasoning_effort": "low",
            "max_tokens": 16,
            "max_completion_tokens": 32,
        },
        {
            "Authorization": f"Bearer {token}",
            "Content-Type": "application/json",
            "Accept": "application/json",
        },
    )


if __name__ == "__main__":
    main()
