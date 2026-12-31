#!/usr/bin/env python3
"""Compare the Rust UTC rule iterator with python-dateutil."""

import calendar
import datetime
import pathlib
import random
import subprocess

from dateutil.rrule import rrulestr


def cases():
    start = "19970902T090000"
    rules = [
        "FREQ=SECONDLY;INTERVAL=17;COUNT=32",
        "FREQ=MINUTELY;INTERVAL=7;BYSECOND=0,15,45;COUNT=32",
        "FREQ=HOURLY;INTERVAL=3;BYMINUTE=5,35;BYSECOND=10,20;COUNT=32",
        "FREQ=DAILY;COUNT=10",
        "FREQ=DAILY;INTERVAL=3;BYHOUR=9,17;BYMINUTE=15,45;COUNT=32",
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=MO;COUNT=32",
        "FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU;COUNT=32",
        "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1;COUNT=32",
        "FREQ=MONTHLY;BYDAY=TU,TH;BYSETPOS=1,-1;COUNT=32",
        "FREQ=MONTHLY;BYMONTHDAY=1,-1;COUNT=32",
        "FREQ=MONTHLY;BYDAY=2MO,-1FR;COUNT=32",
        "FREQ=MONTHLY;BYDAY=5MO;COUNT=32",
        "FREQ=MONTHLY;BYMONTHDAY=31;COUNT=32",
        "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29;COUNT=20",
        "FREQ=YEARLY;BYDAY=20MO,-1FR;COUNT=32",
        "FREQ=YEARLY;BYMONTH=3,11;BYDAY=2SU;COUNT=32",
        "FREQ=YEARLY;BYYEARDAY=1,100,-1;COUNT=32",
        "FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=MO;WKST=MO;COUNT=32",
        "FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=SU;WKST=SU;COUNT=32",
        "FREQ=DAILY;UNTIL=19970912T090000Z",
        "FREQ=MONTHLY;BYMONTHDAY=1,2,3;BYHOUR=8,10;BYSETPOS=1,-1;COUNT=32",
    ]
    for rule in rules:
        yield start, rule, 32
    for frequency in ["DAILY", "WEEKLY", "MONTHLY", "YEARLY"]:
        for interval in range(2, 6):
            yield "20240101T100000", f"FREQ={frequency};INTERVAL={interval};BYHOUR=9;BYMINUTE=15,45;BYSECOND=10,20;COUNT=24", 24
    # These dates expose century, month-end, and interval anchoring errors.
    for start in ["18991231T090000", "19991231T090000", "20991231T090000"]:
        yield start, "FREQ=MONTHLY;BYMONTHDAY=29,30,31;COUNT=32", 32
        yield start, "FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29;COUNT=8", 8
    rng = random.Random(5545)
    for _ in range(100):
        frequency = rng.choice(["DAILY", "WEEKLY", "MONTHLY", "YEARLY"])
        interval = rng.randint(1, 5)
        if frequency == "DAILY":
            filters = f"BYDAY={rng.choice(['MO,WE,FR', 'TU,TH', 'SA,SU'])}"
        elif frequency == "WEEKLY":
            filters = f"BYDAY=TU,SU;WKST={rng.choice(['MO', 'SU', 'WE'])}"
        elif frequency == "MONTHLY":
            filters = rng.choice([
                "BYMONTHDAY=1,15,-1", "BYDAY=1MO,-1FR",
                "BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1", "BYMONTHDAY=31",
            ])
        else:
            filters = rng.choice([
                "BYMONTH=2;BYMONTHDAY=29", "BYYEARDAY=1,200,-1",
                "BYMONTH=3,11;BYDAY=2SU", "BYWEEKNO=1;BYDAY=MO",
            ])
        start_hour = rng.choice([8, 10, 18])
        yield f"20240101T{start_hour:02d}0000", f"FREQ={frequency};INTERVAL={interval};{filters};BYHOUR=9,17;BYMINUTE=15,45;BYSECOND=10,20;COUNT=24", 24


def main():
    root = pathlib.Path(__file__).resolve().parent.parent
    vectors = list(cases())
    executable = root / "target/debug/examples/oracle"
    payload = "".join(f"{start}|{rule}|{limit}\n" for start, rule, limit in vectors)
    run = subprocess.run(
        [str(executable)], input=payload, text=True, capture_output=True, check=True, timeout=120,
    )
    lines = run.stdout.splitlines()
    if len(lines) != len(vectors):
        raise AssertionError(f"expected {len(vectors)} responses, got {len(lines)}")
    for (start, rule, limit), actual in zip(vectors, lines, strict=True):
        date = datetime.datetime.strptime(start, "%Y%m%dT%H%M%S").replace(
            tzinfo=datetime.timezone.utc,
        )
        iterator = iter(rrulestr(rule, dtstart=date))
        expected = []
        for _ in range(limit):
            occurrence = next(iterator, None)
            if occurrence is None:
                break
            expected.append(calendar.timegm(occurrence.utctimetuple()))
        values = [int(value) for value in actual.split(",") if value]
        if values != expected:
            raise AssertionError(f"{start} {rule}\nRust: {values}\ndateutil: {expected}")
    print(f"{len(vectors)} recurrence vectors match python-dateutil")


if __name__ == "__main__":
    main()
