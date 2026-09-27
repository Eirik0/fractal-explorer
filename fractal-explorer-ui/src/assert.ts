/** Asserts that a condition is true, throwing an error if it is not; this function is removed from production builds. */
export function assert(condition: unknown, message?: string): asserts condition {
  if (!condition) {
    throw new Error(message ?? "Assertion failed");
  }
}
