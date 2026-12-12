#!/usr/bin/env python3
"""One-shot raw Chat/Responses requests matching Norte's small live fixtures."""

import http.client
import json
import os
import re
import ssl
from typing import Any

ORIGIN = "api.subq.ai"
MODEL = "subq-savant-1.4"
PROMPT = "Reply with exactly the word BLUE."
MAX_RESPONSE_BYTES = 1_000_000
CONVERSATION_ID = re.compile(r"conv_[A-Za-z0-9_]{1,150}\Z")


def credential() -> str:
    token = os.environ.get("SUBQ_API_KEY")
    if not token:
        raise RuntimeError("Set SUBQ_API_KEY to run live SubQ checks")
    return token


def request(path: str, body: dict[str, Any], token: str) -> tuple[int, Any]:
    connection = http.client.HTTPSConnection(
        ORIGIN, context=ssl.create_default_context(), timeout=90
    )
    try:
        connection.request(
            "POST",
            path,
            body=json.dumps(body, separators=(",", ":")),
            headers={
                "Authorization": f"Bearer {token}",
                "Content-Type": "application/json",
                "Accept": "application/json",
            },
        )
        response = connection.getresponse()
        raw = response.read(MAX_RESPONSE_BYTES)
        try:
            payload = json.loads(raw)
        except (json.JSONDecodeError, UnicodeDecodeError):
            payload = None
        return response.status, payload
    finally:
        connection.close()


def usage_counts(payload: Any, wire: str) -> dict[str, int | None]:
    usage = payload.get("usage") if isinstance(payload, dict) else None
    if not isinstance(usage, dict):
        return {"input_tokens": None, "output_tokens": None, "reasoning_tokens": None, "cached_input_tokens": None}
    if wire == "chat":
        prompt_details = usage.get("prompt_tokens_details")
        completion_details = usage.get("completion_tokens_details")
        return {
            "input_tokens": integer(usage.get("prompt_tokens")),
            "output_tokens": integer(usage.get("completion_tokens")),
            "reasoning_tokens": integer(completion_details.get("reasoning_tokens"))
            if isinstance(completion_details, dict)
            else None,
            "cached_input_tokens": integer(prompt_details.get("cached_tokens"))
            if isinstance(prompt_details, dict)
            else None,
        }
    input_details = usage.get("input_tokens_details")
    output_details = usage.get("output_tokens_details")
    return {
        "input_tokens": integer(usage.get("input_tokens")),
        "output_tokens": integer(usage.get("output_tokens")),
        "reasoning_tokens": integer(output_details.get("reasoning_tokens"))
        if isinstance(output_details, dict)
        else None,
        "cached_input_tokens": integer(input_details.get("cached_tokens"))
        if isinstance(input_details, dict)
        else None,
    }


def integer(value: Any) -> int | None:
    return value if isinstance(value, int) and not isinstance(value, bool) else None


def chat(token: str) -> None:
    path = "/v1/chat/completions"
    body = {
        "model": MODEL,
        "messages": [{"role": "user", "content": PROMPT}],
        "max_tokens": 256,
    }
    status, payload = request(path, body, token)
    choices = payload.get("choices") if isinstance(payload, dict) else None
    choice = choices[0] if isinstance(choices, list) and choices else {}
    message = choice.get("message") if isinstance(choice, dict) else None
    text = message.get("content") if isinstance(message, dict) else None
    print(
        json.dumps(
            {
                "case": "raw-chat-matched-blue",
                "origin": ORIGIN,
                "path": path,
                "status": status,
                "model": MODEL,
                "answer_matches": text.strip() == "BLUE" if isinstance(text, str) else False,
                "finish_reason": choice.get("finish_reason") if isinstance(choice, dict) else None,
                "usage": usage_counts(payload, "chat"),
            },
            sort_keys=True,
        )
    )


def responses(token: str) -> None:
    path = "/v1/responses"
    body = {
        "model": MODEL,
        "input": PROMPT,
        "max_output_tokens": 256,
        "store": False,
    }
    status, payload = request(path, body, token)
    conversation_id = None
    if isinstance(payload, dict):
        conversation = payload.get("conversation")
        candidate = conversation.get("id") if isinstance(conversation, dict) else None
        if isinstance(candidate, str) and CONVERSATION_ID.fullmatch(candidate):
            conversation_id = candidate

    text = ""
    if isinstance(payload, dict):
        output = payload.get("output")
        if isinstance(output, list):
            for item in output:
                if not isinstance(item, dict) or item.get("type") != "message":
                    continue
                content = item.get("content")
                if not isinstance(content, list):
                    continue
                for part in content:
                    if isinstance(part, dict) and part.get("type") == "output_text":
                        value = part.get("text")
                        if isinstance(value, str):
                            text += value

    deletion_status = delete_conversation(conversation_id, token) if conversation_id else None
    if conversation_id and deletion_status != 200:
        raise RuntimeError("SubQ Responses conversation cleanup was not confirmed")
    print(
        json.dumps(
            {
                "case": "raw-responses-matched-blue",
                "origin": ORIGIN,
                "path": path,
                "status": status,
                "response_status": payload.get("status") if isinstance(payload, dict) else None,
                "model": MODEL,
                "answer_matches": text.strip() == "BLUE",
                "response_id_observed": isinstance(payload, dict)
                and isinstance(payload.get("id"), str),
                "conversation_cleanup_status": deletion_status,
                "usage": usage_counts(payload, "responses"),
            },
            sort_keys=True,
        )
    )


def delete_conversation(conversation_id: str, token: str) -> int:
    connection = http.client.HTTPSConnection(
        ORIGIN, context=ssl.create_default_context(), timeout=30
    )
    try:
        connection.request(
            "DELETE",
            f"/v1/conversations/{conversation_id}",
            headers={"Authorization": f"Bearer {token}", "Accept": "application/json"},
        )
        response = connection.getresponse()
        response.read(MAX_RESPONSE_BYTES)
        return response.status
    finally:
        connection.close()


def main() -> None:
    token = credential()
    chat(token)
    responses(token)


if __name__ == "__main__":
    main()
