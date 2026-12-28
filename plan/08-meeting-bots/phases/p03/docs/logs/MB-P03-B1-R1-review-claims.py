"""Run from repository root with a fresh disposable PostgreSQL database name as argv[1]."""
import sys, subprocess
from pathlib import Path
assert sys.argv[1].startswith('mb08_p03_review_')
cmd=['psql','-XAtq','-v','ON_ERROR_STOP=1','-d',sys.argv[1]]
def sql(s):
    return subprocess.check_output(cmd+['-c',s],text=True).strip()
def stmt(name,a,b):
    return '\n'.join(Path('src/adapters/persistence/meetings/'+name+'.rs').read_text().splitlines()[a-1:b]).split('"')[1]
co,job,pub=stmt('media',147,159),stmt('media',166,183),stmt('publication',297,307)
A,B,C,worker=("'00000000-0000-0000-0000-00000000000%d'"%n for n in range(1,5))
sql(f"""
CREATE TABLE meeting_sessions(company_id uuid,id uuid,generation bigint,status text,visibility text,deletion_requested_at timestamptz);
CREATE TABLE company_meeting_settings(company_id uuid,last_media_claim_at timestamptz);
CREATE TABLE meeting_jobs(company_id uuid,id uuid,meeting_session_id uuid,generation bigint, action text,attempts int, state text, created_at timestamptz DEFAULT now(), available_at timestamptz DEFAULT now(), lease_owner uuid,lease_execution uuid,lease_expires_at timestamptz);
INSERT INTO company_meeting_settings VALUES({A},NULL),({B},now());
INSERT INTO meeting_sessions VALUES({A},{A},1,'transcribing','private',NULL),({B},{B},1,'transcribing','private',NULL),({C},{C},1,'completed','channel_shared',NULL);
INSERT INTO meeting_jobs VALUES({A},{A},{A},1,'transcribe_audio',0,'pending'),({B},{B},{B},1,'transcribe_audio',0,'pending'),({C},{C},{C},1,'publish',15,'pending');
""")
holder=subprocess.Popen(cmd,text=True,stdin=subprocess.PIPE,stdout=subprocess.PIPE)
try:
    holder.stdin.write(f'BEGIN; SELECT id FROM meeting_jobs WHERE id={A} FOR UPDATE;\n')
    holder.stdin.flush()
    assert holder.stdout.readline().strip()==A.strip("'")
    for n in range(2):
        result=sql(f'BEGIN; PREPARE company(int) AS {co}; EXECUTE company(6); PREPARE job(uuid,uuid,int) AS {job}; EXECUTE job({A},{worker},6); ROLLBACK;').splitlines()
        assert result[0]==A.strip("'")
        print('tick',n,'company',result[0],'jobs claimed',len(result)-1)
    print('second tenant eligible, targeted control',sql(f'BEGIN; PREPARE job(uuid,uuid,int) AS {job}; EXECUTE job({B},{worker},6); ROLLBACK;').split('|')[0])
finally:
    holder.communicate('ROLLBACK;\n')
claim=f'PREPARE publish(uuid) AS {pub}; EXECUTE publish({worker});'
print('last publish claim',sql(claim).split('|')[0])
sql(f"UPDATE meeting_jobs SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE id={C}")
for n in range(2):
    print('reclaim',n,'jobs claimed',len(sql(claim).splitlines()),'state attempts expired',sql(f'SELECT state,attempts,lease_expires_at<=clock_timestamp() FROM meeting_jobs WHERE id={C}'))
