/**
 * Structured logging.
 *
 * Logs go to stderr; results (addresses, summaries, decoded accounts) go to
 * stdout through `output.ts`, so a result can be piped or saved without log
 * lines in it. On a terminal the log is human-readable, otherwise it is one
 * JSON object per line. Both destinations are synchronous: the scripts end
 * with `process.exitCode`, and a log line must never be lost on the way out.
 */

import { pino } from "pino";
import type { Logger } from "pino";
import { PinoPretty } from "pino-pretty";

export type LogLevel = "debug" | "info" | "warn" | "error";

export type { Logger };

const STDERR_FD = 2;

/** Field names that must never reach a log line, whatever object carries them. */
const REDACTED_PATHS = [
  "secretKey",
  "privateKey",
  "keypair",
  "keypairBytes",
  "*.secretKey",
  "*.privateKey",
  "*.keypair",
  "*.keypairBytes",
];

export function createLogger(level: LogLevel, module: string): Logger {
  const options = {
    level,
    base: { module },
    timestamp: pino.stdTimeFunctions.isoTime,
    formatters: {
      level: (label: string): { level: string } => ({ level: label }),
    },
    redact: { paths: REDACTED_PATHS, censor: "[redacted]" },
  };
  if (process.stderr.isTTY) {
    return pino(
      options,
      PinoPretty({
        destination: STDERR_FD,
        sync: true,
        colorize: true,
        translateTime: "UTC:yyyy-mm-dd HH:MM:ss.l'Z'",
        ignore: "pid,hostname,module",
        messageFormat: "[{module}] {msg}",
      }),
    );
  }
  return pino(options, pino.destination({ dest: STDERR_FD, sync: true }));
}

/** A logger that discards everything, for tests. */
export function createSilentLogger(): Logger {
  return pino({ level: "silent" });
}
