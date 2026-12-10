"""Chat groups — SPEC/features/protocol-chat.md."""

from __future__ import annotations

import re
from typing import Any, Dict, Optional, Tuple, Union

from .canonical import MAX_SAFE_INT
from .object import SharedObject

__all__ = ["MAX_GROUPS", "MAX_MEMBERS", "MAX_POSTS", "MAX_TEXT", "ChatGroup", "WIRE_TYPE"]

WIRE_TYPE = "app.chat"
MAX_GROUPS = 32
MAX_MEMBERS = 32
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


class _Group:
    def __init__(self) -> None:
        self.members: set[str] = set()
        self.keys: Dict[str, str] = {}
        self.posts: Dict[Tuple[str, int], PostPayload] = {}


class ChatGroup(SharedObject):
    def __init__(self) -> None:
        self._groups: Dict[str, _Group] = {}

    def is_valid(self, message: Any) -> bool:
        return self._parse(message) is not None

    def receive(self, message: Any) -> None:
        parsed = self._parse(message)
        if parsed is None:
            return
        op = parsed[0]
        group_name = parsed[1]
        author = parsed[2]
        if op == "join":
            pk = parsed[3]
            group = self._groups.setdefault(group_name, _Group())
            group.members.add(author)
            if pk is not None:
                group.keys[author] = pk
        elif op == "leave":
            group = self._groups[group_name]
            group.members.discard(author)
            group.keys.pop(author, None)
            if not group.members and not group.posts:
                del self._groups[group_name]
        else:
            field, value = parsed[3]
            self._groups[group_name].posts[(author, parsed[4])] = (field, value)

    def state(self) -> Dict[str, Any]:
        return {"groups": self._group_list()}

    def _group_list(self) -> list:
        groups = []
        for name in sorted(self._groups):
            group = self._groups[name]
            posts = []
            for (author, seq), (field, value) in group.posts.items():
                post: Dict[str, Any] = {"author": author, "seq": seq, field: value}
                posts.append(post)
            posts.sort(key=lambda post: (post["seq"], post["author"]))
            entry: Dict[str, Any] = {
                "name": name,
                "members": sorted(group.members),
                "posts": posts,
            }
            if group.keys:
                entry["keys"] = [
                    {"author": author, "pk": group.keys[author]}
                    for author in sorted(group.keys)
                ]
            groups.append(entry)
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
            pk = message.get("pk")
            if pk is not None and not _valid_pk(pk):
                return None
            return ("join", group, author, pk)
        if op == "leave":
            existing = self._groups.get(group)
            if existing is None or author not in existing.members:
                return None
            return ("leave", group, author, None)
        payload = _post_payload(message)
        if payload is None:
            return None
        seq = message.get("seq")
        if not _is_int(seq) or not (0 <= seq <= MAX_SAFE_INT):
            return None
        existing = self._groups.get(group)
        if existing is None or author not in existing.members:
            return None
        if (author, seq) in existing.posts or len(existing.posts) >= MAX_POSTS:
            return None
        field, value = payload
        return ("post", group, author, (field, value), seq)