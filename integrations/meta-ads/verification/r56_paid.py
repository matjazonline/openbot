"""Check the exact physical paid stream and its logical coverage for R56."""

from collections import defaultdict
from pathlib import Path
import json


MODEL_GROUPS = {
    "w1": 37,
    "w1-report": 40,
    "w1-profit": 45,
    "w1-hooks": 20,
    "w1-shop": 37,
    "w1-profit-hooks": 28,
    "w1-profit-shop": 37,
}
RANK_HEAD = {"w1-profit": 41, "w1-profit-hooks": 24}
COMMON_GROUPS = {"PreviewReady": 3, "FileCommitted": 8, "ViewsVerified": 4, "DenialsVerified": 5}


def records(root, pattern):
    return [json.loads(path.read_bytes()) for path in sorted(root.glob(pattern))]


def expected_stages(profile, shape_only):
    groups = {"Setup": 4 if profile.startswith("w1-profit") else 3, "Admit": 1}
    if profile.endswith(("-hooks", "-shop")):
        groups["InitialDrive"] = 51 if profile.endswith("-hooks") else 46
        groups["Resume"] = 1
    groups["ModelReady"] = MODEL_GROUPS[profile]
    if not shape_only:
        groups.update(COMMON_GROUPS)
    return groups


def charged_local(events_by_debit, local):
    evidence = events_by_debit[local["debit"]]
    [charge] = [item for item in evidence if item["event"] == "other_charge"]
    exact = charge["exact"]
    assert charge["owner"] == "worker_authority" and exact["size"] == 1
    assert exact["turn"] == local["turn"]
    assert exact["scope"] == {key: local[key] for key in ("company", "run", "execution", "job")}
    [close] = [item for item in evidence if item["event"] == "debit_closed" and item["changed"] == 1]
    assert close["lane"] == charge["lane"]
    return charge


def debit_evidence(events):
    by_debit = defaultdict(list)
    for event in events:
        if debit := event.get("debit"):
            by_debit[debit].append(event)
    return by_debit


def verify_paid(root, profile, events, shape=None):
    producer = records(root, "r51-paid-[0-9]*.json")
    native = records(root, "r51-native-paid-[0-9]*.json")
    assert len(producer) == len(native)
    assert [path.name for path in sorted(root.glob("r51-paid-[0-9]*.json"))] == [
        f"r51-paid-{index:03}.json" for index in range(len(producer))
    ]
    assert [path.name for path in sorted(root.glob("r51-native-paid-[0-9]*.json"))] == [
        f"r51-native-paid-{index:03}.json" for index in range(len(producer))
    ]
    expected = expected_stages(profile, shape is not None)
    stages = defaultdict(list)
    last = -1
    for sent, received in zip(producer, native):
        assert sent["profile"] == profile
        assert all(received.get(key) == value for key, value in sent.items())
        assert last <= received["pre_read_ns"] <= received["receipt_ns"]
        last = received["receipt_ns"]
        stages[sent["stage"]].append(received)
    assert list(stages) == list(expected)
    events_by_debit = debit_evidence(events)
    turns, debits = set(), set()
    for stage, limit in expected.items():
        covered = 0
        ready = None
        next_scope = None
        physical_groups = 0
        widths = {}
        for receipt in stages[stage]:
            assert receipt["group"] == covered + 1 <= limit
            kind, local, rows = (receipt[key] for key in ("kind", "local", "committed"))
            if kind == "ready":
                assert ready is None and rows is None
                if next_scope is not None:
                    assert (receipt["execution"], receipt["job"]) == next_scope
                    next_scope = None
                ready = receipt
                continue
            assert kind == "settled"
            assert ready is not None or (
                receipt["purpose"].startswith("Returned(") and local is None and rows is None
            )
            if ready is not None:
                for key in ("job", "execution", "root", "burst", "purpose", "local"):
                    assert ready[key] == receipt[key]
            if local is None:
                assert rows is None
                width = 1
            else:
                assert ready is not None
                assert local["job"] == receipt["job"] and local["execution"] == receipt["execution"]
                assert local["turn"] not in turns and local["debit"] not in debits
                turns.add(local["turn"])
                debits.add(local["debit"])
                charged_local(events_by_debit, local)
                width = len(rows)
                assert width in (1, 2)
                assert (rows[0]["execution"], rows[0]["job"]) == (local["execution"], local["job"])
                assert receipt["purpose"].startswith(f'Local(Step {{ name: "{rows[0]["step"]}"')
                head = stage == "ModelReady" and covered + 1 == RANK_HEAD.get(profile)
                tail = stage == "ModelReady" and covered == RANK_HEAD.get(profile)
                if width == 2:
                    assert head
                    assert (rows[0]["next_execution"], rows[0]["next_job"]) == (
                        rows[1]["execution"], rows[1]["job"]
                    )
                    assert rows[0]["execution"] != rows[1]["execution"]
                    assert rows[0]["job"] != rows[1]["job"]
                if head:
                    assert (rows[0]["step"], rows[0]["route"], rows[0]["next_step"]) == (
                        "ranked_winner", "success", "rank_eligible"
                    )
                if tail or width == 2:
                    assert (rows[-1]["step"], rows[-1]["route"], rows[-1]["next_step"]) == (
                        "rank_eligible", "choice:current", "performance"
                    )
                if head or tail:
                    next_scope = (rows[-1]["next_execution"], rows[-1]["next_job"])
                    assert all(next_scope)
            widths[covered + 1] = width
            covered += width
            physical_groups += 1
            ready = None
        assert covered == limit and ready is None and next_scope is None
        if stage == "ModelReady" and profile in RANK_HEAD:
            head = RANK_HEAD[profile]
            assert widths[head] in (1, 2)
            assert physical_groups == limit - (widths[head] - 1)
            if shape is not None:
                assert widths[head] == (2 if shape == "grouped" else 1)
    if "Resume" in expected:
        # The whole Resume phase has one request, occupying its original two named positions.
        positions = records(root, "r51-charge-position-*.json")
        resume = [entry for entry in positions if entry["stage"] == "Resume"]
        assert len(resume) == 2
        assert all(entry["accepted"] and entry["group"] == 1 for entry in resume)
        assert len({str(entry["evidence"]["turn"]) for entry in resume}) == 1


def verify_snapshot(root, mode, events, load):
    snapshot = load("r51-snapshot-result.json")
    assert snapshot == load("r56-native-snapshot.json")
    assert snapshot["mode"] == mode and (root / "r56-snapshot-ack").read_bytes() == b"OK"
    outcome = load("r51-native-outcome.json")
    assert outcome["accepted"] and outcome["snapshot_control"] == mode and not outcome["shape_only"]
    assert outcome["elapsed_ns"] < 700_000_000_000
    [ready] = [
        stamp for stamp in records(root, "r51-native-paid-[0-9]*.json")
        if stamp["stage"] == "ModelReady" and stamp["group"] == 37 and stamp["kind"] == "ready"
    ]
    assert ready["job"] == snapshot["job"] and ready["root"] == snapshot["root"]
    assert ready["execution"] == snapshot["execution"]
    by_debit = debit_evidence(events)
    original = charged_local(by_debit, ready["local"])
    owned = [
        event for event in events
        if event.get("event") == "other_charge" and event.get("owner") == "worker_authority"
        and event["exact"]["scope"] == original["exact"]["scope"]
    ]
    attempts = snapshot["trace"]["attempts"]
    chronology = snapshot["trace"]["events"]
    verify_snapshot_queries(mode, chronology)
    if mode == "serialized":
        assert snapshot["group"] == 38 and snapshot["failure"] is None
        assert len(attempts) == 1 and attempts[0]["outcome"] == "committed"
        assert owned == [original]
    elif mode == "overlap":
        assert snapshot["group"] == 37 and snapshot["failure"] is not None
        assert attempts[0]["outcome"] == "rolled_back" and attempts[0]["error"]
        assert owned == [original]
    else:
        assert mode == "rollback" and snapshot["group"] == 37 and snapshot["failure"] is not None
        assert attempts[0]["outcome"] == "rolled_back"
        recovery = snapshot["recovery"]
        assert recovery["aborted_successor"] != recovery["durable_successor"]
        [recovered] = recovery["trace"]["attempts"]
        assert recovered["outcome"] == "committed"
        assert recovered["completed"][0]["next"] == recovery["durable_successor"]
        [first, second] = owned
        assert first == original and second["debit"] != original["debit"]
        assert second["exact"]["turn"] != original["exact"]["turn"]
        assert second["exact"]["pin"] == original["exact"]["pin"]
        assert charged_local(by_debit, {**ready["local"], "turn": second["exact"]["turn"],
                                        "debit": second["debit"]}) == second


def verify_snapshot_queries(mode, chronology):
    observed_ns = [event["ns"] for event in chronology]
    assert observed_ns == sorted(observed_ns)
    [due] = intervals(chronology, "candidate_due_enter", "candidate_due_exit")
    reads = intervals(chronology, "read_enter", "read_exit")
    writes = intervals(chronology, "body_enter", "sql_exit")
    sql = intervals(chronology, "sql_enter", "sql_exit")
    hard = intervals(chronology, "hard_enter", "hard_exit")
    assert len(writes) == len(sql) == len(hard) and writes
    assert due[0] <= due[1] <= hard[0][0]
    [post] = intervals(chronology, "post_query_enter", "post_query_exit")
    assert hard[-1][1] <= post[0] < post[1]

    def enclosed(query):
        return any(begin <= query[0] < query[1] <= end for begin, end in reads)

    assert enclosed(post)
    assert all(outer[0] <= body[0] < body[1] == outer[1] for outer, body in zip(sql, writes))
    assert all(
        window[0] <= envelope[0] < envelope[1] <= window[1]
        and window[1] - window[0] < 1_100_000_000
        for window, envelope in zip(hard, sql)
    )
    requested = [event["ns"] for event in chronology if event["event"] == "probe_requested"]
    probes = intervals(chronology, "probe_query_enter", "probe_query_exit")
    if mode == "rollback":
        assert not requested and not probes
        outcome = intervals(chronology, "rollback_enter", "rollback_exit")
    else:
        [request] = requested
        [probe] = probes
        assert hard[0][0] <= request < sql[0][1]
        assert request <= probe[0] and enclosed(probe)
        if mode == "overlap":
            first = writes[0]
            assert max(probe[0], first[0]) < min(probe[1], first[1])
            outcome = intervals(chronology, "rollback_enter", "rollback_exit")
        else:
            assert mode == "serialized"
            assert len(writes) == 1 and hard[0][1] <= probe[0] < post[0]
            assert all(end <= sql[0][0] or start >= sql[0][1] for start, end in reads)
            outcome = intervals(chronology, "commit_enter", "commit_exit")
    assert outcome and writes[0][0] <= outcome[0][0] < outcome[0][1] <= writes[0][1]


def intervals(events, begin, end):
    pending = None
    result = []
    for entry in events:
        if entry["event"] == begin:
            assert pending is None
            pending = entry["ns"]
        if entry["event"] == end and pending is not None:
            result.append((pending, entry["ns"]))
            pending = None
    assert pending is None
    return result
