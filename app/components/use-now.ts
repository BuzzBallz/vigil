"use client";

import { useEffect, useState } from "react";

/** Unix seconds, ticking every second from the instant the server rendered. */
export function useNow(serverNow: number): number {
  const [now, setNow] = useState(serverNow);
  useEffect(() => {
    const timer = setInterval(() => {
      setNow(Math.floor(Date.now() / 1000));
    }, 1000);
    return () => {
      clearInterval(timer);
    };
  }, []);
  return now;
}
