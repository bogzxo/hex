"""What {{ident}} offers to other programs."""

__all__ = ["greeting"]


def greeting(name: str) -> str:
    """A line that greets somebody by name."""
    return f"Hello, {name}!"
