"""Demo C: token expiration under wall-clock rollback.

Two implementations are provided:

* ``NaiveTokenService`` decides expiry purely from the wall clock. A clock
  rollback after expiry makes the token valid again.
* ``SafeTokenService`` also records a monotonic deadline, so a rollback cannot
  resurrect an expired token.
"""

from dataclasses import dataclass
from datetime import timedelta
from typing import Optional

from timefault_python import Clock


@dataclass
class Token:
    subject: str
    issued_at: object
    expires_at: object
    monotonic_expires_at: Optional[float]


class NaiveTokenService:
    """BUG: expiry depends only on wall time."""

    def __init__(self, clock: Clock, ttl: timedelta) -> None:
        self.clock = clock
        self.ttl = ttl

    def issue(self, subject: str) -> Token:
        now = self.clock.now()
        return Token(subject, now, now + self.ttl, None)

    def is_valid(self, token: Token) -> bool:
        return self.clock.now() < token.expires_at


class SafeTokenService:
    """Expiry uses both wall time and the monotonic clock."""

    def __init__(self, clock: Clock, ttl: timedelta) -> None:
        self.clock = clock
        self.ttl = ttl

    def issue(self, subject: str) -> Token:
        now = self.clock.now()
        return Token(
            subject,
            now,
            now + self.ttl,
            self.clock.monotonic() + self.ttl.total_seconds(),
        )

    def is_valid(self, token: Token) -> bool:
        if self.clock.monotonic() >= token.monotonic_expires_at:
            return False
        return self.clock.now() < token.expires_at
