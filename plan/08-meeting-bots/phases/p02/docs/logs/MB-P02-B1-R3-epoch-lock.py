"""Exercise the PostgreSQL settings and observation locks in both orders."""
import os
import subprocess
import sys
import time
import uuid

database = sys.argv[1]
company, actor, account, department, principal = (str(uuid.uuid4()) for _ in range(5))
psql = ['psql', '-XAtq', '-v', 'ON_ERROR_STOP=1', database]


def run(sql):
    return subprocess.check_output([*psql, '-c', sql], text=True, timeout=5).strip()


def start(name):
    return subprocess.Popen(psql, text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            env={**os.environ, 'PGAPPNAME': name})


def send(process, *lines):
    process.stdin.write('\n'.join(lines) + '\n')
    process.stdin.flush()


def waiting(name):
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        event = run(f"SELECT wait_event_type FROM pg_stat_activity WHERE application_name='{name}'")
        if event == 'Lock':
            return
        time.sleep(0.05)
    raise RuntimeError(f'{name} did not wait for the other transaction')


def close(process):
    send(process, 'COMMIT;', '\\q')
    output, _ = process.communicate(timeout=5)
    assert process.returncode == 0
    return output.strip()


settings = """PREPARE put_settings AS UPDATE company_meeting_settings SET enabled=$2,remote_enabled=$3,in_person_enabled=$4,
        max_concurrent_meetings=$5,max_meeting_duration_minutes=$6,default_bot_display_name=$7,revision=revision+1
        WHERE company_id=$1;"""
observe = """PREPARE observe_epoch AS SELECT CASE WHEN enabled AND remote_enabled THEN remote_capture_epoch END
         FROM company_meeting_settings WHERE company_id=$1 FOR SHARE;"""
read_epoch = f"EXECUTE observe_epoch('{company}');"


def toggle(state):
    return f"EXECUTE put_settings('{company}',{state},{state},false,1,60,'Epoch fixture');"


run(f"""INSERT INTO users (id,username,email) VALUES ('{actor}','lock-{actor}','{actor}@example.test');
        INSERT INTO companies(id,user_id,name,slug) VALUES('{company}','{actor}','Epoch fixture','lock-{actor}');
        INSERT INTO departments(id,company_id,name,slug,is_root,icon,created_by)
          VALUES('{department}','{company}','Epoch fixture','lock-{actor}',true,'building',jsonb_build_object('actor_type','system','actor_id',NULL,'actor_name','System'));
        INSERT INTO principals(id,company_id,kind,user_id,display_label)
          VALUES('{principal}','{company}','person','{actor}','Epoch fixture');
        INSERT INTO department_members(company_id,department_id,principal_id,access_level)
          VALUES('{company}','{department}','{principal}',9);
        INSERT INTO department_roles(company_id,department_id,principal_id,role)
          VALUES('{company}','{department}','{principal}','owner');
        INSERT INTO company_meeting_settings(company_id,enabled,remote_enabled,provider_account_id,provider_kind,
            encrypted_provider_api_key,encrypted_webhook_secret) VALUES('{company}',true,true,'{account}','recall','example','example');""")
processes = []
try:
    # Writer wins. Hold both settings changes invisible while observation tries to take the shared lock.
    writer = start('r3-settings-first')
    reader = start('r3-observe-second')
    processes.extend([writer, reader])
    old_epoch = int(run(f"{observe} {read_epoch}"))
    send(writer, 'BEGIN;', settings, toggle('false'), toggle('true'), "SELECT 'writer took settings lock';")
    assert writer.stdout.readline().strip() == 'writer took settings lock'
    send(reader, 'BEGIN;', observe, read_epoch)
    waiting('r3-observe-second')
    close(writer)
    later = int(close(reader))
    assert later == old_epoch + 1
    print(f'Settings-first: settlement waited and read the committed new epoch ({old_epoch} -> {later}).')

    # Reader wins. The update waits until settlement can commit under the observed epoch.
    reader = start('r3-observe-first')
    writer = start('r3-settings-second')
    processes.extend([reader, writer])
    send(reader, 'BEGIN;', observe, read_epoch)
    assert int(reader.stdout.readline()) == later
    send(writer, 'BEGIN;', settings, toggle('false'))
    waiting('r3-settings-second')
    close(reader)
    close(writer)
    assert run(f"{observe} EXECUTE observe_epoch('{company}');") == ''
    print('Settlement-first: settings disable waited for settlement; the committed disabled row returns no active epoch.')
finally:
    for process in processes:
        if process.poll() is None:
            process.kill()
            process.wait(timeout=5)
    run(f"""DELETE FROM companies WHERE id='{company}';
            DELETE FROM departments WHERE company_id='{company}';
            DELETE FROM principals WHERE company_id='{company}';
            DELETE FROM users WHERE id='{actor}';""")
