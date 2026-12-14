#!/usr/bin/env python3
"""Check permissioned VK audio metadata access without downloading media."""
import argparse
import getpass
import json
import re
import sys
import unittest
from urllib.error import HTTPError, URLError
from urllib.parse import urlencode, urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener

MAX_RESPONSE = 512 * 1024
API_VERSION = "5.199"


def track_key(value):
    try:
        url = urlsplit(value)
        if (
            url.scheme != "https"
            or url.netloc not in ("vk.ru", "vk.com", "www.vk.com", "www.vk.ru")
            or url.query
            or url.fragment
        ):
            raise ValueError("Invalid VK audio link")
    except ValueError:
        raise ValueError("Invalid VK audio link") from None
    match = re.fullmatch(
        r"/audio(-?[1-9][0-9]{0,18}_[1-9][0-9]{0,18})(?:_[A-Za-z0-9]{1,128})?",
        url.path,
    )
    if not match:
        raise ValueError("Invalid VK audio link")
    return match.group(1)


def summarize(payload):
    if not isinstance(payload, dict):
        return {"status": "invalid_response"}
    if "error" in payload:
        error = payload["error"]
        code = error.get("error_code") if isinstance(error, dict) else None
        status = {
            5: "authentication_required",
            6: "rate_limited",
            7: "permission_denied",
            15: "access_denied",
            27: "authentication_required",
            28: "authentication_required",
            29: "rate_limited",
        }.get(code, "api_error") if type(code) is int else "api_error"
        return {"status": status, "error_code": code if type(code) is int else None}
    items = payload.get("response")
    if isinstance(items, dict):
        items = items.get("items")
    if not isinstance(items, list):
        return {"status": "invalid_response"}
    if not items:
        return {"status": "not_found"}
    valid = [item for item in items[:10] if isinstance(item, dict)]
    if not valid:
        return {"status": "invalid_response"}
    # Never echo URLs, error messages, raw payloads or credentials.
    return {
        "status": "metadata_available",
        "tracks": [
            {
                "owner_id": item.get("owner_id") if type(item.get("owner_id")) is int else None,
                "id": item.get("id") if type(item.get("id")) is int else None,
                "duration": item.get("duration") if type(item.get("duration")) is int else None,
                "has_media_url": isinstance(item.get("url"), str) and bool(item["url"]),
            }
            for item in valid
        ],
    }


class NoRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def request_metadata(method, params, token):
    if method not in ("audio.getById", "audio.search"):
        raise ValueError("Unsupported method")
    body = urlencode({**params, "v": API_VERSION, "access_token": token}).encode()
    request = Request(
        "https://api.vk.com/method/" + method,
        data=body,
        headers={"User-Agent": "MeowWave-VK-probe/0.1"},
        method="POST",
    )
    try:
        with build_opener(NoRedirect()).open(request, timeout=15) as response:
            data = response.read(MAX_RESPONSE + 1)
        if len(data) > MAX_RESPONSE:
            return {"status": "response_too_large"}
        return summarize(json.loads(data))
    except HTTPError as error:
        return {"status": "http_error", "http_status": error.code}
    except (URLError, OSError):
        return {"status": "network_error"}
    except (ValueError, UnicodeError):
        return {"status": "invalid_response"}


class ProbeTests(unittest.TestCase):
    def test_links(self):
        self.assertEqual(
            track_key("https://vk.ru/audio2000086935_456246394_abc123"),
            "2000086935_456246394",
        )
        self.assertEqual(track_key("https://vk.com/audio-123_456"), "-123_456")
        for value in (
            "https://vk.ru.evil.test/audio1_2",
            "https://vk.ru@evil.test/audio1_2",
            "http://vk.ru/audio1_2",
            "https://vk.ru/audio1_2?token=secret",
            "https://vk.ru/audio1_2/extra",
        ):
            with self.assertRaises(ValueError):
                track_key(value)

    def test_response(self):
        result = summarize({"response": {"items": [
            {"id": 2, "owner_id": 1, "duration": 180, "url": "https://example.test/secret"}
        ]}})
        self.assertEqual(result["status"], "metadata_available")
        self.assertTrue(result["tracks"][0]["has_media_url"])
        self.assertNotIn("secret", json.dumps(result))
        self.assertEqual(summarize({"response": []}), {"status": "not_found"})
        self.assertEqual(summarize({"response": None}), {"status": "invalid_response"})
        self.assertEqual(
            summarize({"error": {"error_code": 15, "error_msg": "secret"}}),
            {"status": "access_denied", "error_code": 15},
        )
        self.assertEqual(summarize({"error": {"error_code": 6}})["status"], "rate_limited")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--url")
    group.add_argument("--search")
    group.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return 0 if unittest.TextTestRunner().run(
            unittest.defaultTestLoader.loadTestsFromTestCase(ProbeTests)
        ).wasSuccessful() else 1
    if args.url:
        try:
            params = {"audios": track_key(args.url)}
        except ValueError as error:
            parser.error(str(error))
        method = "audio.getById"
    else:
        query = args.search.strip()
        if not query or len(query) > 200 or any(ord(c) < 32 for c in query):
            parser.error("Search query must contain 1–200 printable characters")
        method = "audio.search"
        params = {"q": query, "count": 10}
    if not sys.stdin.isatty():
        parser.error("An interactive terminal is required for token entry")
    token = getpass.getpass("Authorized VK access token: ").strip()
    if not token:
        parser.error("Token is required")
    result = request_metadata(method, params, token)
    print(json.dumps(result, ensure_ascii=False))
    return 0 if result["status"] == "metadata_available" else 1


if __name__ == "__main__":
    sys.exit(main())
