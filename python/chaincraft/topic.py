"""Topic pub/sub — SPEC/features/protocol-pubsub.md."""

from __future__ import annotations

import re
from typing import Any, Dict, List, Mapping, Sequence, Tuple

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


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


def _name(value: Any) -> bool:
    return isinstance(value, str) and _NAME.fullmatch(value) is not None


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
        self.posts: Dict[Tuple[str, int], str] = {}


class TopicGroup(SharedObject):
    def __init__(self) -> None:
        self._topics: Dict[str, _Topic] = {}

    def is_valid(self, message: Any) -> bool:
        return self._parse(message) is not None

    def receive(self, message: Any) -> None:
        parsed = self._parse(message)
        if parsed is None:
            return
        op, topic_name, peer, text, seq = parsed
        if op == "subscribe":
            topic = self._topics.setdefault(topic_name, _Topic())
            topic.subscribers.add(peer)
        elif op == "unsubscribe":
            topic = self._topics[topic_name]
            topic.subscribers.discard(peer)
            if not topic.subscribers and not topic.posts:
                del self._topics[topic_name]
        else:
            self._topics[topic_name].posts[(peer, seq)] = text

    def state(self) -> Dict[str, Any]:
        topics = []
        for name in sorted(self._topics):
            topic = self._topics[name]
            posts = [
                {"peer": peer, "seq": seq, "text": text}
                for (peer, seq), text in topic.posts.items()
            ]
            posts.sort(key=lambda post: (post["seq"], post["peer"]))
            topics.append(
                {
                    "name": name,
                    "subscribers": sorted(topic.subscribers),
                    "posts": posts,
                }
            )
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
            return ("subscribe", topic, peer, None, None)
        if op == "unsubscribe":
            existing = self._topics.get(topic)
            if existing is None or peer not in existing.subscribers:
                return None
            return ("unsubscribe", topic, peer, None, None)
        text = message.get("text")
        seq = message.get("seq")
        if not isinstance(text, str) or not (1 <= len(text) <= MAX_TEXT):
            return None
        if not _is_int(seq) or not (0 <= seq <= MAX_SAFE_INT):
            return None
        existing = self._topics.get(topic)
        if existing is None or peer not in existing.subscribers:
            return None
        if (peer, seq) in existing.posts or len(existing.posts) >= MAX_POSTS:
            return None
        return ("publish", topic, peer, text, seq)