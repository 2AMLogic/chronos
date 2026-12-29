#!/usr/bin/env python3
"""Record process overlap and answer the combinational bench's measurements."""

import os
from pathlib import Path
import sys
import time

deck = sys.stdin.read().splitlines()
cell = next(line.split()[-1] for line in deck if line.startswith("X"))
temp = next(line.split()[1] for line in deck if line.startswith(".temp"))
log = Path(os.environ["CHRONOS_CHAR_TEST_LOG"])


def record(event):
    with log.open("a") as stream:
        stream.write(f"{event} {temp} {cell}\n")


record("start")
try:
    # Rendezvous at the first two cells' listings to establish real overlap
    # independent of the scheduler. A serialized run never enters this gate.
    if "CHRONOS_CHAR_TEST_RENDEZVOUS" in os.environ and cell in ("INV", "BAD"):
        log.with_suffix(f".{temp}-{cell}").touch()
        peer = "BAD" if cell == "INV" else "INV"
        deadline = time.monotonic() + 10
        while not log.with_suffix(f".{temp}-{peer}").exists():
            if time.monotonic() >= deadline:
                sys.exit("second worker never started")
            time.sleep(0.01)
    if "listing deck" in deck:
        print(".end")
    elif cell == "BAD":
        sys.exit("no operating point for BAD")
    else:
        print("leakage = -1e-9\ndelay = 1e-12\nslew = 2e-12\ncharge = 1e-15\nsupply = -2e-15")
finally:
    record("end")
