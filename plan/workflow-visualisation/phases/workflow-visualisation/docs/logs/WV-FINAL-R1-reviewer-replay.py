from pathlib import Path
import collections,hashlib,subprocess,re,json
full=Path('WV-B56-R2-full-check.txt').read_text()
summary=full.split('==> Summary\n')[-1]
counts=collections.Counter(line.split(' ')[0] for line in summary.splitlines() if line.startswith(('PASS ','FAIL ')))
assert counts==dict(PASS=27,FAIL=18) and summary.endswith('Exit status: 1\n')
print('Original gate outcome:',dict(counts))
assert summary in Path('WV-FINAL-R1-full-summary.txt').read_text()
print('Gate summary matches unmodified runner')
def failures(start,end):
 data=full.split('==> '+start+'\n')[1].split('==> '+end+'\n')[0]
 return set(re.findall(r'^test (\S+) \.\.\. FAILED$',data,re.M))
def successful(file):
 text=Path(file+'.txt').read_text()
 assert 'Exit status: 0' in text, file
 tests=set(re.findall(r'^test (\S+) \.\.\. ',text,re.M))
 assert len(tests)>0 and text.count('test result: ok. 1 passed; 0 failed;')==len(tests), (file,len(tests))
 return tests
db=failures('Database-backed test suite (isolated network)','Ignored browser fixture producers')
stock=failures('Stack budget','Lease budget')
gmail=failures('Ignored browser fixture producers','Browser protocols using native markup')
assert (len(db),len(stock),len(gmail))==(22,15,1)
replays=['WV-B56-R5-bundle-scanner']+['WV-FINAL-R1-'+k for k in ['environment-utf8','cloudroom-pinned-peer','doop-final-scope','blueprint-journey-final-repeat','learning-queue','delayed-message-commit','cloudroom_protocol_rust_node_command_hash_preserves_exact_deadline_and_text','cloudroom_submission_rust_node_evidence_has_thread_without_turn_or_terminal_authority']]
matches=set()
for k in replays:
 tests=successful(k)
 print(k,'matches database failures',len(db & tests))
 matches.update(tests)
assert db==matches, (db-matches,matches-db)
assert stock==successful('WV-FINAL-R1-stack-failed-cases')
assert 'RUST_MIN_STACK=2097152' in Path('WV-FINAL-R1-stack-failed-cases.txt').read_text()
assert gmail==successful('WV-B56-R6-gmail-final-linked')
for theme in ['dark','light']:assert 'Gmail '+theme+' browser scalar limits, workflow, history, and fresh read rerun passed' in Path('WV-B56-R6-gmail-final-linked.txt').read_text()
print('Exact failed test names matched across all 22 library, 15 stack and one ignored Gmail scenario. Original aggregate remains failed.')
for k in ['agent_history_level_history_reader_rechecks_demotion_and_inflight_raise_after_payload_fetch','jev_end_to_end_mixed_thresholds_automatic_and_uncertain_human']:
 n=full.count(k+' ... ok')
 assert n>=1
 print('Actual runner successful:',k,n)

