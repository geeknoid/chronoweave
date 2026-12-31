#!/usr/bin/env python3
"""Verify the interval certificate against chrono-tz 0.10.4's complete bundled data."""

import json
import pathlib
import re
import subprocess
import sys


def main():
    if len(sys.argv) > 1:
        package = pathlib.Path(sys.argv[1])
    else:
        metadata = json.loads(subprocess.check_output(
            ["cargo", "metadata", "--locked", "--all-features", "--format-version", "1"]
        ))
        entry, = [p for p in metadata["packages"] if p["name"] == "chrono-tz"]
        assert entry["version"] == "0.10.4", entry["version"]
        package = pathlib.Path(entry["manifest_path"]).parent
    resolver = (pathlib.Path(__file__).resolve().parents[1]
                / "crates/chronoweave/src/chrono/chrono_resolver.rs").read_text()
    version = re.search(r'const CERTIFICATE_VERSION: &str = "([^"]+)";', resolver)[1]
    spacing = re.search(r'const MIN_TRANSITION_SPACING: i64 = ([\d_]+);', resolver)[1]
    bounds = re.search(r'const CERTIFIED_OFFSETS: .* = \(([-\d_]+), ([-\d_]+)\);', resolver)
    source = (package / "src/prebuilt/timezones.rs").read_text()
    directory = (package / "src/prebuilt/directory.rs").read_text()
    assert f'IANA_TZDB_VERSION: &str = "{version}"' in directory
    enum = source.split("pub enum Tz {", 1)[1].split("\n}", 1)[0]
    expected = len(re.findall(r"^    \w+,$", enum, re.MULTILINE))
    offsets = []
    separations = []
    zones = 0
    for name, body in re.findall(r"Tz::(\w+) => \{(.*?)\n            \},", source, re.DOTALL):
        first = re.search(
            r"first:\s*FixedTimespan\s*\{\s*utc_offset:\s*(-?\d+),\s*dst_offset:\s*(-?\d+)", body,
        )
        assert first is not None, name
        zones += 1
        previous_offset = sum(map(int, first.groups()))
        offsets.append(previous_offset)
        previous_change = None
        for timestamp, utc, dst in re.findall(
            r"\((-?\d+), FixedTimespan \{ utc_offset: (-?\d+), dst_offset: (-?\d+)", body,
        ):
            timestamp = int(timestamp)
            offset = int(utc) + int(dst)
            offsets.append(offset)
            if offset != previous_offset:
                if previous_change is not None:
                    separations.append(timestamp - previous_change)
                previous_change = timestamp
                previous_offset = offset
    assert zones == expected == 597, (zones, expected)
    assert (min(offsets), max(offsets)) == tuple(map(int, bounds.groups()))
    assert min(separations) == int(spacing)
    print(f"{zones} zones: offsets [{min(offsets)}, {max(offsets)}], minimum change separation {min(separations)} seconds")


if __name__ == "__main__":
    main()
