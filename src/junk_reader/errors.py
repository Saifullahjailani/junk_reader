"""The one error a file can be refused with."""

from collections.abc import Iterator
from contextlib import contextmanager


class Refused(ValueError):
    """The file can't be read as asked: the message says why, in words for people.

    Errors of the system (no memory, too many open files) are never turned into this.
    """


MOST_SHOWN = 200


def shown(text: object) -> str:
    """A name from the file, cut short enough for a message: a name may be megabytes."""
    text = str(text)
    return text if len(text) <= MOST_SHOWN else f"{text[:MOST_SHOWN]}..."


@contextmanager
def told_not_a_place() -> Iterator[None]:
    """What a resume_from that place() never gave fails with, as a TypeError."""
    try:
        yield
    except (KeyError, TypeError, ValueError, IndexError, AttributeError) as error:
        raise TypeError(
            f"resume_from is not what place() gave: {shown(repr(error))}"
        ) from None
