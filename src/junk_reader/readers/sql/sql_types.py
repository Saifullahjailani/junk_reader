"""What the types of SQL servers are taken as, in their dumps."""

import re

from junk_reader.fields import DataType

# The first that fits, by how a type starts. Any other is text
_TYPES = (
    (DataType.BOOLEAN, r"bool|bit\b(?!\s*varying)(?:\s*\(1\))?\s*\Z|tinyint\s*\(1\)"),
    (
        DataType.INTEGER,
        r"(?:tiny|small|medium|big)?int(?:eger|\d)?\b|(?:small|big)?serial\d?\b|year",
    ),
    (
        DataType.DECIMAL,
        r"decimal|dec\b|numeric|real|double|float|(?:small)?money|number",
    ),
    (DataType.DATETIME, r"date(?!(?:multi)?range)|time(?!uuid)|smalldatetime"),
    (
        DataType.BINARY,
        r"(?:var)?binary|(?:tiny|medium|long)?blob|bytea|image|rowversion",
    ),
    (DataType.OBJECT, r"jsonb?\b|hstore"),
)
_TYPE = {kind: re.compile(pattern, re.IGNORECASE) for kind, pattern in _TYPES}


def type_of(remote: str) -> DataType:
    """ "varchar(255)" as text, "int unsigned" as integer, "text[]" as list."""
    if remote.endswith("[]") or remote.lower().endswith(" array"):
        return DataType.LIST
    kinds = (kind for kind, pattern in _TYPE.items() if pattern.match(remote))
    return next(kinds, DataType.TEXT)


def is_printable(text: str) -> bool:
    return all(character.isprintable() or character in "\t\r\n" for character in text)


def bytes_to_text(data: bytes) -> str:
    """As text when they are UTF-8 text, else as hex: 0xff00."""
    try:
        text = data.decode()
    except UnicodeDecodeError:
        return f"0x{data.hex()}"
    return text if is_printable(text) else f"0x{data.hex()}"
