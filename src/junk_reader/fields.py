"""What a column holds, the same for every kind of file."""

from dataclasses import dataclass
from enum import StrEnum


class DataType(StrEnum):
    """What a column holds. Every value is given as text; this tells what it was."""

    TEXT = "text"
    INTEGER = "integer"
    DECIMAL = "decimal"
    BOOLEAN = "boolean"
    DATETIME = "datetime"
    BINARY = "binary"
    OBJECT = "object"
    LIST = "list"


@dataclass(frozen=True, slots=True)
class Field:
    """A column that a SQL dump declares in CREATE TABLE, or a CSV column.

    `remote_type` is as the dump writes it: "varchar(255)".
    """

    name: str
    type: DataType
    remote_type: str
    nullable: bool = True
    primary_key: bool = False
