from pathlib import Path
from subprocess import PIPE, Popen, run
from time import monotonic, sleep
from urllib.parse import urlparse
from uuid import uuid4
import os

url = os.environ["DATABASE_URL"]
address = urlparse(url)
assert address.hostname in {"localhost", "127.0.0.1"}
assert address.port == 50243 and address.path == "/open_bots_test"
psql = ["psql", url, "-qXAt", "-v", "ON_ERROR_STOP=1", "-v", "VERBOSITY=verbose"]
def sql(statement):
    result = run(psql, text=True, input=statement, capture_output=True, timeout=15)
    assert result.returncode == 0, result.stderr
    return result.stdout.strip()

scope = Path("plan/01-eval-sandbox-companies/phases/p01/docs/logs/ESC-P01-B1-R1-B-scope.sql").read_text()
function = scope[scope.index("CREATE FUNCTION"):scope.index("DO $$")]
owner, subject, original, standin = (uuid4() for _ in range(4))
nonce = owner.hex[:16]
source, sandbox = sql(f"""BEGIN;
{function}
INSERT INTO users (id,username,email,password_hash) VALUES
    ('{owner}', 'owner-{nonce}', 'owner-{nonce}@example.test','hash'),
    ('{subject}', 'person-{nonce}', 'person-{nonce}@example.test','hash');
SELECT pg_temp.company_with_root('{owner}','production',NULL,'r2-race-{nonce}') AS source
\\gset
SELECT pg_temp.company_with_root('{owner}','eval_sandbox',:'source','sbx-r2-race-{nonce}') AS sandbox
\\gset
INSERT INTO principals(id,company_id,kind,user_id,display_label)
VALUES ('{original}',:'source','person','{subject}','Retiring person');
INSERT INTO department_members(company_id,department_id,principal_id,access_level)
SELECT company_id,id,'{original}',3 FROM departments WHERE company_id=:'source' AND is_root;
INSERT INTO principals(id,company_id,kind,display_label)
VALUES ('{standin}',:'sandbox','standin','Mapping candidate');
COMMIT;
SELECT :'source',:'sandbox';""").split("|")

try:
    with Popen(psql, stdin=PIPE, stdout=PIPE, stderr=PIPE, text=True, bufsize=1) as retire:
        retire.stdin.write(
            f"BEGIN; UPDATE principals SET kind='external',user_id=NULL WHERE id='{original}'; "
            "SELECT pg_backend_pid();\n"
        )
        retire.stdin.flush()
        retiring = int(retire.stdout.readline().strip())
        with Popen(psql, stdin=PIPE, stdout=PIPE, stderr=PIPE, text=True, bufsize=1) as writer:
            writer.stdin.write("SELECT pg_backend_pid();\n")
            writer.stdin.flush()
            writing = int(writer.stdout.readline().strip())
            writer.stdin.write(
                "INSERT INTO sandbox_standins(company_id,principal_id,source_company_id,source_principal_id) "
                f"VALUES ('{sandbox}','{standin}','{source}','{original}');\n"
            )
            writer.stdin.flush()
            deadline = monotonic() + 8
            while sql(f"SELECT {retiring}=ANY(pg_blocking_pids({writing}));") != "t":
                assert monotonic() < deadline and writer.poll() is None, "Mapping did not wait for retirement"
                sleep(0.01)
            print("Mapping competed with retirement and waited for the held principal lock.")
            retire.stdin.write("COMMIT;\n")
            retire.stdin.flush()
            retire.stdin.close()
            assert retire.wait(timeout=10) == 0
            assert writer.wait(timeout=10) != 0
            error = writer.stderr.read()
            assert "sandbox_standins_kind" in error, error
            print("Mapping refused after retirement committed: sandbox_standins_kind.")
    assert sql(f"SELECT count(*) FROM sandbox_standins WHERE company_id='{sandbox}';") == "0"
    print("The losing transaction left no mapping.")
finally:
    sql(f"DELETE FROM companies WHERE id='{sandbox}'; DELETE FROM companies WHERE id='{source}'; DELETE FROM users WHERE id IN ('{owner}','{subject}');")
