# pytest-timefault

pytest plugin exposing TimeFault virtual clocks as fixtures.

```python
def test_token_expires(timefault_clock):
    expires_at = timefault_clock.now() + timedelta(hours=1)
    timefault_clock.advance(timedelta(hours=1))
    assert timefault_clock.now() >= expires_at
```

Run under TimeFault to receive the scenario's final virtual time:

```bash
timefault run --scenario scenarios/security/token-expiration.yaml -- pytest tests/
```

Options: `--timefault-now`, `--timefault-tz`, `--timefault-patch` (requires the
optional `time-machine` package).
