"""Chat groups — SPEC/features/protocol-chat.md."""

from __future__ import annotations

import re
from typing import Any, Dict, Tuple

from .canonical import MAX_SAFE_INT
from .object import SharedObject

__all__ = ["MAX_GROUPS", "MAX_MEMBERS", "MAX_POSTS", "MAX_TEXT", "ChatGroup", "WIRE_TYPE"]

WIRE_TYPE = "app.chat"
MAX_GROUPS = 32
MAX_MEMBERS = 32
MAX_POSTS = 64
MAX_TEXT = 1024

_NAME = re.compile(r"^[A-Za-z0-9._-]{1,64}$")


def _is_int(value: Any) -> bool:
    return isinstance(value, int) and value is not True and value is not False


def _name(value: Any) -> bool:
    return isinstance(value, str) and _NAME.fullmatch(value) is not None


class _Group:
    def __init__(self) -> None:
        self.members: set[str] = set()
        self.posts: Dict[Tuple[str, int], str] = {}


class ChatGroup(SharedObject):
    def __init__(self) -> None:
        self._groups: Dict[str, _Group] = {}

    def is_valid(self, message: Any) -> bool:
        return self._parse(message) is not None

    def receive(self, message: Any) -> None:
        parsed = self._parse(message)
        if parsed is None:
            return
        op, group_name, author, text, seq = parsed
        if op == "join":
            group = self._groups.setdefault(group_name, _Group())
            group.members.add(author)
        elif op == "leave":
            group = self._groups[group_name]
            group.members.discard(author)
            if not group.members and not group.posts:
                del self._groups[group_name]
        else:
            self._groups[group_name].posts[(author, seq)] = text

    def state(self) -> Dict[str, Any]:
        return {"groups": self._group_list()}

    def _group_list(self) -> list:
        groups = []
        for name in sorted(self._groups):
            group = self._groups[name]
            posts = [
                {"author": author, "seq": seq, "text": text}
                for (author, seq), text in group.posts.items()
            ]
            posts.sort(key=lambda post: (post["seq"], post["author"]))
            groups.append(
                {
                    "name": name,
                    "members": sorted(group.members),
                    "posts": posts,
                }
            )
        return groups

    def _parse(self, message: Any):
        if not isinstance(message, dict) or message.get("app") != "chat":
            return None
        op = message.get("op")
        group = message.get("group")
        author = message.get("author")
        if op not in ("join", "leave", "post"):
            return None
        if not _name(group) or not _name(author):
            return None
        if op == "join":
            existing = self._groups.get(group)
            if existing is None and len(self._groups) >= MAX_GROUPS:
                return None
            if existing is not None and author not in existing.members:
                if len(existing.members) >= MAX_MEMBERS:
                    return None
            return ("join", group, author, None, None)
        if op == "leave":
            existing = self._groups.get(group)
            if existing is None or author not in existing.members:
                return None
            return ("leave", group, author, None, None)
        text = message.get("text")
        seq = message.get("seq")
        if not isinstance(text, str) or not (1 <= len(text) <= MAX_TEXT):
            return None
        if not _is_int(seq) or not (0 <= seq <= MAX_SAFE_INT):
            return None
        existing = self._groups.get(group)
        if existing is None or author not in existing.members:
            return None
        if (author, seq) in existing.posts or len(existing.posts) >= MAX_POSTS:
            return None
        return ("post", group, author, text, seq)