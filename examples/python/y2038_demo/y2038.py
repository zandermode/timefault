"""Demo D: 32-bit Unix timestamp overflow.

``pack_i32`` stores timestamps in a signed 32-bit integer, the layout of many
legacy database columns and binary protocols. One second after
2038-01-19T03:14:07Z it raises ``OverflowError``. ``pack_i64`` is the fix.
"""

import struct


def pack_i32(unix_seconds: int) -> bytes:
    # BUG: overflows at 2147483648.
    return struct.pack("<i", unix_seconds)


def pack_i64(unix_seconds: int) -> bytes:
    return struct.pack("<q", unix_seconds)


def is_expired_i32(now_seconds: int, expires_at: int) -> bool:
    """Legacy expiry check that truncates both sides to signed 32-bit."""
    now32 = struct.unpack("<i", struct.pack("<i", now_seconds))[0]
    return now32 >= expires_at
