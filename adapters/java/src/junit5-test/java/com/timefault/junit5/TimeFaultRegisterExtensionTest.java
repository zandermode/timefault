package com.timefault.junit5;

import static org.junit.jupiter.api.Assertions.assertEquals;

import com.timefault.VirtualClock;
import java.time.Instant;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.extension.RegisterExtension;

class TimeFaultRegisterExtensionTest {

    @RegisterExtension
    static final TimeFaultExtension EXTENSION = new TimeFaultExtension();

    @Test
    void fallsBackToDefaultStartWhenNoAnnotationOrEnvironment(VirtualClock clock) {
        String envWall = System.getenv("TIMEFAULT_WALL_TIME");
        Instant expected = envWall != null && !envWall.isEmpty()
                ? java.time.OffsetDateTime.parse(envWall.trim()).toInstant()
                : Instant.parse("2027-01-01T00:00:00Z");
        assertEquals(expected, clock.instant());
    }
}
