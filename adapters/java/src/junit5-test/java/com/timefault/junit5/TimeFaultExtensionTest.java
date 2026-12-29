package com.timefault.junit5;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertInstanceOf;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.timefault.VirtualClock;
import java.time.Clock;
import java.time.Instant;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.ExtendWith;

@ExtendWith(TimeFaultExtension.class)
@TimeFaultClock(start = "2027-03-14T01:30:00-05:00", timezone = "America/New_York")
class TimeFaultExtensionTest {

    @Test
    void injectsVirtualClockAtConfiguredStart(VirtualClock clock) {
        assertEquals(Instant.parse("2027-03-14T06:30:00Z"), clock.instant());
        assertEquals("America/New_York", clock.getZone().getId());
        assertEquals(0L, clock.monotonicNanos());
    }

    @Test
    void injectsClockInterface(VirtualClock clock, Clock asClock) {
        assertInstanceOf(VirtualClock.class, asClock);
        assertEquals(clock.instant(), asClock.instant());
        assertEquals(clock.millis(), asClock.millis());
    }

    @Test
    void eachTestGetsAFreshClock(VirtualClock clock) {
        assertEquals(0L, clock.monotonicNanos());
        clock.advanceSeconds(90);
        assertEquals(90L * 1_000_000_000L, clock.monotonicNanos());
        assertEquals(Instant.parse("2027-03-14T06:31:30Z"), clock.instant());
    }

    @Test
    @TimeFaultClock(start = "2038-01-19T03:14:07Z", timezone = "UTC")
    void methodAnnotationOverridesClassAnnotation(VirtualClock clock) {
        assertEquals(Instant.parse("2038-01-19T03:14:07Z"), clock.instant());
        assertEquals("UTC", clock.getZone().getId());
        assertTrue(clock.fitsInt32());
        assertFalse(clock.overflowsInt32());
        clock.advanceSeconds(1);
        assertTrue(clock.overflowsInt32());
        assertEquals(2147483648L, clock.unixTimestamp());
    }

    @Test
    @TimeFaultClock(start = "2027-01-01T00:00:00Z", timezone = "UTC", monotonicStartNanos = 5000000000L)
    void monotonicStartIsConfigurable(VirtualClock clock) {
        assertEquals(5_000_000_000L, clock.monotonicNanos());
        assertEquals(5.0, clock.monotonicSeconds());
    }
}
