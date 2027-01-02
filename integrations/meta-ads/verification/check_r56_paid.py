"""Regression cases for the R56 causal transcript checker, without a fixture."""
from r56_paid import verify_snapshot_queries

before = [
    ("candidate_due_enter", 0), ("candidate_due_exit", 10),
    ("hard_enter", 20), ("sql_enter", 21), ("body_enter", 25),
]
post = [
    ("read_enter", 124), ("post_query_enter", 125),
    ("post_query_exit", 137), ("read_exit", 138),
]
probe = [
    ("probe_requested", 26), ("read_enter", 28), ("probe_query_enter", 30),
    ("probe_query_exit", 52), ("read_exit", 55),
]
serial_probe = [
    ("probe_requested", 26), ("read_enter", 106), ("probe_query_enter", 110),
    ("probe_query_exit", 120), ("read_exit", 122),
]
rollback = [("rollback_enter", 60), ("rollback_exit", 80)]
commit = [("commit_enter", 60), ("commit_exit", 80)]
finish = [("sql_exit", 95), ("hard_exit", 100)]


def chronology(*sections):
    return [{"event": event, "ns": stamp} for event, stamp in
            sorted((item for section in sections for item in section), key=lambda item: item[1])]


def reject(name, mode, trace):
    try:
        verify_snapshot_queries(mode, trace)
    except (AssertionError, ValueError):
        print(f"REJECTED {name}")
        return
    raise AssertionError(f"false causal success for {name}")


for mode, trace in [
    ("overlap", chronology(before, probe, rollback, finish, post)),
    ("serialized", chronology(before, serial_probe, commit, finish, post)),
    ("rollback", chronology(before, rollback, finish, post)),
]:
    verify_snapshot_queries(mode, trace)
    print(f"ACCEPTED {mode} with scoped due, exact query and post-outcome boundaries")

wide_envelope = [
    ("probe_requested", 26), ("read_enter", 28), ("probe_query_enter", 110),
    ("probe_query_exit", 120), ("read_exit", 122),
]
reject("read envelope overlaps but actual query starts after SQL", "overlap",
       chronology(before, wide_envelope, rollback, finish, post))
reject("only ordinary post-worker read survives a dropped serialized probe", "serialized",
       chronology(before, [("probe_requested", 26)], commit, finish, post))
late_request = [
    ("probe_requested", 105), ("read_enter", 106), ("probe_query_enter", 110),
    ("probe_query_exit", 120), ("read_exit", 122),
]
reject("serialized probe was only requested after the SQL transaction", "serialized",
       chronology(before, late_request, commit, finish, post))
reject("serialized query starts during the original SQL timer", "serialized",
       chronology(before, probe, commit, finish, post))
reject("queued attempt reaches the original hard cutoff", "serialized",
       chronology(before, serial_probe, commit, [("sql_exit", 95), ("hard_exit", 1_100_000_020)], post))
reject("snapshot has no completed post-worker read", "overlap",
       chronology(before, probe, rollback, finish))
reject("no original pre-entry witness", "serialized",
       chronology(before[2:], serial_probe, commit, finish, post))
reject("no actual rollback bracket", "overlap",
       chronology(before, probe, commit, finish, post))
