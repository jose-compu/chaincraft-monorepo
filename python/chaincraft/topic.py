"""Topic pub/sub — SPEC/features/protocol-pubsub.md."""

from __future__ import annotations

import re
from typing import Any, Dict, List, Mapping, Optional, Sequence, Tuple

from .canonical import MAX_SAFE_INT
from .object import SharedObject

__all__ = [
    "MAX_POSTS",
    "MAX_SUBSCRIBERS",
    "MAX_TEXT",
    "MAX_TOPICS",
    "TopicGroup",
    "WIRE_TYPE",
    "relay_targets",
]

WIRE_TYPE = "app.topic"
MAX_TOPICS = 32
MAX_SUBSCRIBERS = 32
MAX_POSTS = 64
MAX_TEXT = 1024

_NAME = re.compile(r"^[A-Za-z0-9._-]{1,64}$")
_LOWER_HEX = re.compile(r"^[0-9a-f]+$")
_MIN_BOX = 12 + 16 + 1
_MAX_BOX = 12 + 16 + MAX_TEXT

PostPayload = Tuple[str, str]


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


def _name(value: Any) -> bool:
    return isinstance(value, str) and _NAME.fullmatch(value) is not None


def _valid_pk(value: Any) -> bool:
    return isinstance(value, str) and len(value) == 64 and _LOWER_HEX.fullmatch(value) is not None


def _valid_box(value: Any) -> bool:
    if not isinstance(value, str) or not value or _LOWER_HEX.fullmatch(value) is None:
        return False
    if len(value) % 2:
        return False
    raw = len(value) // 2
    return _MIN_BOX <= raw <= _MAX_BOX


def _post_payload(message: dict) -> Optional[PostPayload]:
    has_text = "text" in message
    has_box = "box" in message
    if has_text == has_box:
        return None
    if has_text:
        text = message.get("text")
        if not isinstance(text, str) or not (1 <= len(text) <= MAX_TEXT):
            return None
        return ("text", text)
    box = message.get("box")
    if not _valid_box(box):
        return None
    return ("box", box)


def relay_targets(
    mode: str,
    topic: str,
    subscribers: Mapping[str, Sequence[str]],
    peers: Sequence[str],
) -> List[str]:
    ordered = sorted(peers)
    if mode == "flood":
        return ordered
    if mode == "scoped":
        want = set(subscribers.get(topic, ()))
        return [peer for peer in ordered if peer in want]
    return []


class _Topic:
    def __init__(self) -> None:
        self.subscribers: set[str] = set()
        self.keys: Dict[str, str] = {}
        self.posts: Dict[Tuple[str, int], PostPayload] = {}


class TopicGroup(SharedObject):
    def __init__(self) -> None:
        self._topics: Dict[str, _Topic] = {}

    def is_valid(self, message: Any) -> bool:
        return self._parse(message) is not None

    def receive(self, message: Any) -> None:
        parsed = self._parse(message)
        if parsed is None:
            return
        op = parsed[0]
        topic_name = parsed[1]
        peer = parsed[2]
        if op == "subscribe":
            pk = parsed[3]
            topic = self._topics.setdefault(topic_name, _Topic())
            topic.subscribers.add(peer)
            if pk is not None:
                topic.keys[peer] = pk
        elif op == "unsubscribe":
            topic = self._topics[topic_name]
            topic.subscribers.discard(peer)
            topic.keys.pop(peer, None)
            if not topic.subscribers and not topic.posts:
                del self._topics[topic_name]
        else:
            field, value = parsed[3]
            self._topics[topic_name].posts[(peer, parsed[4])] = (field, value)

    def state(self) -> Dict[str, Any]:
        topics = []
        for name in sorted(self._topics):
            topic = self._topics[name]
            posts = []
            for (peer, seq), (field, value) in topic.posts.items():
                posts.append({"peer": peer, "seq": seq, field: value})
            posts.sort(key=lambda post: (post["seq"], post["peer"]))
            entry: Dict[str, Any] = {
                "name": name,
                "subscribers": sorted(topic.subscribers),
                "posts": posts,
            }
            if topic.keys:
                entry["keys"] = [
                    {"peer": peer, "pk": topic.keys[peer]} for peer in sorted(topic.keys)
                ]
            topics.append(entry)
        return {"topics": topics}

    def subscriber_map(self) -> Dict[str, List[str]]:
        return {
            name: sorted(topic.subscribers) for name, topic in self._topics.items()
        }

    def _parse(self, message: Any):
        if not isinstance(message, dict) or message.get("app") != "topic":
            return None
        op = message.get("op")
        topic = message.get("topic")
        peer = message.get("peer")
        if op not in ("subscribe", "unsubscribe", "publish"):
            return None
        if not _name(topic) or not _name(peer):
            return None
        if op == "subscribe":
            existing = self._topics.get(topic)
            if existing is None and len(self._topics) >= MAX_TOPICS:
                return None
            if existing is not None and peer not in existing.subscribers:
                if len(existing.subscribers) >= MAX_SUBSCRIBERS:
                    return None
            pk = message.get("pk")
            if pk is not None and not _valid_pk(pk):
                return None
            return ("subscribe", topic, peer, pk)
        if op == "unsubscribe":
            existing = self._topics.get(topic)
            if existing is None or peer not in existing.subscribers:
                return None
            return ("unsubscribe", topic, peer, None)
        payload = _post_payload(message)
        if payload is None:
            return None
        seq = message.get("seq")
        if not _is_int(seq) or not (0 <= seq <= MAX_SAFE_INT):
            return None
        existing = self._topics.get(topic)
        if existing is None or peer not in existing.subscribers:
            return None
        if (peer, seq) in existing.posts or len(existing.posts) >= MAX_POSTS:
            return None
        field, value = payload
        return ("publish", topic, peer, (field, value), seq)