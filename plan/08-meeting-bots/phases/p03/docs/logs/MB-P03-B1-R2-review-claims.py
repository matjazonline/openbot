from pathlib import Path
import re
import subprocess
import sys

assert sys.argv[1].startswith('mb08_p03_review_b_')
cmd = ['psql', '-XAtq', '-v', 'ON_ERROR_STOP=1', '-d', sys.argv[1]]
source = Path('src/adapters/persistence/meetings/media.rs').read_text()
co = re.search(r'"(SELECT settings.company_id FROM company_meeting_settings.*?LIMIT 1 FOR UPDATE OF settings SKIP LOCKED)"', source, re.S)[1]
claim = re.search(r'"(WITH candidate AS \(.*?job.meeting_session_id,job.generation,job.action)"', source, re.S)[1]
A, B, worker = (f"'00000000-0000-0000-0000-00000000000{n}'" for n in range(1, 4))
def sql(query):
    return subprocess.check_output(cmd+['-c', query], text=True).strip()
sql(f"""
CREATE TABLE meeting_sessions(company_id uuid,id uuid,generation bigint,status text,visibility text,deletion_requested_at timestamptz);
CREATE TABLE company_meeting_settings(company_id uuid,last_media_claim_at timestamptz);
CREATE TABLE meeting_jobs(company_id uuid,id uuid,meeting_session_id uuid,generation bigint, action text,attempts int, state text, created_at timestamptz DEFAULT now(), available_at timestamptz DEFAULT now(), lease_owner uuid,lease_execution uuid,lease_expires_at timestamptz);
INSERT INTO company_meeting_settings VALUES({A},NULL),({B},now());
INSERT INTO meeting_sessions VALUES({A},{A},1,'transcribing','private',NULL),({B},{B},1,'transcribing','private',NULL);
INSERT INTO meeting_jobs VALUES({A},{A},{A},1,'transcribe_audio',0,'pending'),({B},{B},{B},1,'transcribe_audio',0,'pending');
""")

def attempt(company, excluded):
    array = f'ARRAY[{excluded}::uuid]' if excluded else "'{}'::uuid[]"
    return sql(f"""BEGIN;
      PREPARE company(int,uuid[]) AS {co}; EXECUTE company(6,{array});
      PREPARE job(uuid,uuid,int) AS {claim}; EXECUTE job({company},{worker},6);
      ROLLBACK;""").splitlines()

holder = subprocess.Popen(cmd, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
try:
    holder.stdin.write(f'BEGIN; SELECT id FROM meeting_jobs WHERE id={A} FOR UPDATE;\n')
    holder.stdin.flush()
    assert holder.stdout.readline().strip() == A.strip("'")
    for tick in range(2):
        blocked = attempt(A, None)
        assert blocked == [A.strip("'")]
        healthy = attempt(B, A)
        assert healthy[0] == B.strip("'") and len(healthy) == 2
        assert healthy[1].split('|')[0] == B.strip("'")
        print(f'tick {tick + 1}: first tenant selected but locked, second tenant eligible and claimed')
finally:
    holder.communicate('ROLLBACK;\n')
recovered = attempt(A, None)
assert recovered[0] == A.strip("'") and recovered[1].split('|')[0] == A.strip("'")
print('released first tenant: same eligible job now claims under its company lock')
# Keep the entire first scan page locked and give the last company a ready unlocked job.
bound = int(re.search(r'const MAX_MEDIA_COMPANY_SCAN: usize = (\d+);',source)[1])
sql(f"""
TRUNCATE company_meeting_settings,meeting_sessions,meeting_jobs;
INSERT INTO company_meeting_settings SELECT n::text::uuid,NULL FROM (SELECT lpad(i::text,32,'0') AS n FROM generate_series(1,{bound+1}) i) series;
INSERT INTO meeting_sessions SELECT company_id,company_id,1,'transcribing','private',NULL FROM company_meeting_settings;
INSERT INTO meeting_jobs SELECT company_id,company_id,company_id,1,'transcribe_audio',0,'pending' FROM company_meeting_settings;
""")
holder = subprocess.Popen(cmd, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
try:
    holder.stdin.write(f'BEGIN; SELECT id FROM meeting_jobs ORDER BY id LIMIT {bound} FOR UPDATE;\n')
    holder.stdin.flush()
    locked = [holder.stdout.readline().strip() for _ in range(bound)]
    for tick in range(2):
        excluded=[]
        for i in range(bound):
            array="'{"+",".join(excluded)+"}'::uuid[]"
            rows=sql(f"""BEGIN; PREPARE company(int,uuid[]) AS {co}; EXECUTE company(6,{array});
            PREPARE job(uuid,uuid,int) AS {claim}; EXECUTE job('{locked[i]}',{worker},6); ROLLBACK;""").splitlines()
            assert rows == [locked[i]]
            excluded.append(rows[0])
        print(f'tick {tick+1} covered the same {bound} locked jobs, no claim at the scan bound')
    last=sql('SELECT id FROM meeting_jobs ORDER BY id DESC LIMIT 1')
    result=sql(f"""BEGIN; PREPARE job(uuid,uuid,int) AS {claim}; EXECUTE job('{last}',{worker},6); ROLLBACK;""")
    assert result.split('|')[0]==last
    print('eligible and claimable behind the locked page',last)
finally:
    holder.communicate('ROLLBACK;\n')
