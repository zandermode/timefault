package com.timefault.junit5;

import com.timefault.VirtualClock;
import java.time.Clock;
import java.time.Instant;
import java.time.OffsetDateTime;
import java.time.ZoneId;
import java.util.Map;
import org.junit.jupiter.api.extension.BeforeEachCallback;
import org.junit.jupiter.api.extension.ExtensionContext;
import org.junit.jupiter.api.extension.ParameterContext;
import org.junit.jupiter.api.extension.ParameterResolver;

/**
 * JUnit 5 extension that injects a fresh {@link VirtualClock} into each test.
 *
 * <p>Register it with {@code @ExtendWith(TimeFaultExtension.class)} (or
 * {@code @RegisterExtension}) and declare a {@code VirtualClock} or
 * {@code java.time.Clock} parameter. Optional {@link TimeFaultClock} on the
 * test method or class configures the start instant; otherwise
 * {@code TIMEFAULT_WALL_TIME} from the TimeFault runner is used, falling back
 * to {@code 2027-01-01T00:00:00Z} when the test runs standalone.
 *
 * <pre>{@code
 * @ExtendWith(TimeFaultExtension.class)
 * @TimeFaultClock(start = "2027-03-14T01:30:00-05:00", timezone = "America/New_York")
 * class TokenExpiryTest {
 *     @Test
 *     void expiresAfterOneHour(VirtualClock clock) {
 *         clock.advanceSeconds(3600);
 *         assertEquals(1, clock.unixTimestamp() - start);
 *     }
 * }
 * }</pre>
 *
 * <p>Honest scope: this extension provides dependency injection for test
 * methods. It does not patch {@code Instant.now()} or
 * {@code System.currentTimeMillis()}; pass the injected {@code Clock} to the
 * code under test.
 */
public final class TimeFaultExtension implements BeforeEachCallback, ParameterResolver {
    private static final ExtensionContext.Namespace NS =
            ExtensionContext.Namespace.create(TimeFaultExtension.class);
    private static final String CLOCK_KEY = "clock";
    private static final String DEFAULT_START = "2027-01-01T00:00:00Z";

    @Override
    public void beforeEach(ExtensionContext context) {
        TimeFaultClock annotation = findAnnotation(context);
        Map<String, String> env = System.getenv();
        String start = annotation != null && !annotation.start().isEmpty()
                ? annotation.start()
                : env.getOrDefault("TIMEFAULT_WALL_TIME", "");
        if (start.isEmpty()) start = DEFAULT_START;
        String timezone = annotation != null && !annotation.timezone().isEmpty()
                ? annotation.timezone()
                : env.getOrDefault("TIMEFAULT_TIMEZONE", "UTC");
        long mono;
        if (annotation != null && annotation.monotonicStartNanos() >= 0) {
            mono = annotation.monotonicStartNanos();
        } else {
            String envMono = env.getOrDefault("TIMEFAULT_MONOTONIC_NS", "0");
            try {
                mono = Long.parseLong(envMono.trim());
            } catch (NumberFormatException e) {
                throw new IllegalStateException("TIMEFAULT_MONOTONIC_NS is not a number: " + envMono, e);
            }
        }
        Instant instant = OffsetDateTime.parse(start.trim()).toInstant();
        VirtualClock clock = new VirtualClock(instant, mono, ZoneId.of(timezone));
        context.getStore(NS).put(CLOCK_KEY, clock);
    }

    private static TimeFaultClock findAnnotation(ExtensionContext context) {
        TimeFaultClock onMethod = context.getTestMethod()
                .map(m -> m.getAnnotation(TimeFaultClock.class))
                .orElse(null);
        if (onMethod != null) return onMethod;
        return context.getTestClass()
                .map(c -> c.getAnnotation(TimeFaultClock.class))
                .orElse(null);
    }

    private static VirtualClock clock(ExtensionContext context) {
        VirtualClock clock = context.getStore(NS).get(CLOCK_KEY, VirtualClock.class);
        if (clock == null) {
            throw new IllegalStateException(
                    "TimeFaultExtension: no clock in store; was beforeEach called?");
        }
        return clock;
    }

    @Override
    public boolean supportsParameter(ParameterContext parameter, ExtensionContext context) {
        Class<?> type = parameter.getParameter().getType();
        return type == VirtualClock.class || type == Clock.class;
    }

    @Override
    public Object resolveParameter(ParameterContext parameter, ExtensionContext context) {
        return clock(context);
    }
}
