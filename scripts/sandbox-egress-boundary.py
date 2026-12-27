#!/usr/bin/env python3
"""Compare Rust outbound network call sites with the reviewed ownership inventory."""

from collections import Counter
import re
from pathlib import Path
import subprocess
import sys

from rust_source import production, tokens


CONSTRUCTORS = re.compile(
    r"(?P<anchor>\b(?:[A-Za-z_]\w*\s*::\s*)*"
    r"(?:Client|ClientBuilder|PinnedClient|ProviderHttp|EndpointPolicy|TransportSender"
    r"|AsyncSmtpTransport|SmtpTransport|TcpStream|UdpSocket|Socket|PgListener"
    r"|Resolver|TokioAsyncResolver|MessageAuthenticator|CloudroomClient|TcpSocket|TlsConnector)\s*"
    r"(?:::\s*<[^>]*>\s*)?::\s*"
    r"(?:builder(?:_dangerous|_with_config)?|new(?:_quad9|_cloudflare|_google)?|google|client_resolved|from_url|relay|starttls_relay"
    r"|connect(?:_timeout|_with)?|open|from_system_conf|tokio_from_system_conf|tokio))\s*\("
    r"|(?P<default_client>\b(?:[A-Za-z_]\w*\s*::\s*)*(?:Client|ClientBuilder)\s*::\s*default)\s*\("
    r"|(?P<socket_setup>\b(?:[A-Za-z_]\w*\s*::\s*)*"
    r"(?:UdpSocket\s*::\s*(?:bind|from_std|from_raw_fd|from_raw_socket)"
    r"|TcpSocket\s*::\s*new_v[46]))\s*\("
    r"|(?P<datagram>\b(?:[A-Za-z_]\w*\s*::\s*)*(?:UdpSocket|Socket)\s*::\s*"
    r"(?:send|try_send|poll_send|(?:try_|poll_)?send_to(?:_vectored)?)"
    r"|\.\s*(?:try_|poll_)?send_to(?:_vectored)?)\s*\("
    r"|(?P<wire>\b(?:connect_async(?:_tls_with_config)?|client_async(?:_tls_with_config)?|lookup_host|lookup_ip|txt_lookup"
    r"|send_raw|send_mime|send_smtp|outbound_http|client_resolved|connect_websocket"
    r"|raw_completion|completion_model|provider_transport))\s*\("
    r"|(?P<send>\.\s*(?:send\s*\(\s*\)|(?:send|execute)\s*\(\s*(?:request|message|email|mail)\b))"
    r"|(?P<short>\b(?:reqwest|ureq|isahc)\s*::\s*(?:get|post|request))\s*\("
)
ALIASES = re.compile(
    r"\b(?:Client|ClientBuilder|AsyncSmtpTransport|SmtpTransport|TcpStream|UdpSocket"
    r"|Socket|PgListener|Resolver|TokioAsyncResolver|connect_async|lookup_host)"
    r"\s+as\s+(?P<alias>[A-Za-z_]\w*)"
)
NETWORK_DEPENDENCY = re.compile(
    r"^(?P<key>[\w-]+)\s*=\s*(?:\{.*?package\s*=\s*\"(?P<package>[^\"]+)\")?"
)
NETWORK_PACKAGES = {
    "reqwest", "ureq", "isahc", "hyper", "hyper-util", "tokio-tungstenite",
    "lettre", "hickory-resolver", "trust-dns-resolver", "socket2", "rig-core",
    "rig-agent", "rmcp", "mail-auth", "aws-sdk-s3", "google-cloud-storage",
}


def rust_sites(source):
    # Test-only items can appear anywhere in a file. Keep every following production item.
    source = " ".join(production(tokens(source)))
    for match in CONSTRUCTORS.finditer(source):
        anchor = match.group(match.lastgroup)
        yield re.sub(r"\s+", "", anchor)
    for match in ALIASES.finditer(source):
        # Classify both the alias itself and its use regardless of constructor spelling.
        alias = match["alias"]
        yield f"alias:{alias}"
        for use in re.finditer(rf"\b{re.escape(alias)}\s*(?:::|\()", source):
            yield f"alias-use:{alias}"


def dependency_sites(source):
    for line in source.splitlines():
        match = NETWORK_DEPENDENCY.match(line)
        if match and (match["package"] or match["key"]) in NETWORK_PACKAGES:
            yield f"dependency:{match['key']}:{match['package'] or match['key']}"


def test_source(path):
    return any(part in {"tests", "test_support", "examples", "benches"} or part.endswith(("_tests", "_e2e"))
               for part in path.parts) or path.stem.endswith(("_tests", "_test_support", "_test_server")) \
        or path.stem in {"tests", "test_support"}


def discover(root):
    listing = subprocess.run(
        ["rg", "--files", "-g", "*.rs", "-g", "Cargo.toml"],
        cwd=root, text=True, capture_output=True, check=True,
    )
    sites = Counter()
    for path in map(Path, listing.stdout.splitlines()):
        if test_source(path):
            continue
        scan = rust_sites if path.suffix == ".rs" else dependency_sites
        for anchor in scan((root / path).read_text()):
            sites[str(path), anchor] += 1
    return sites


def approved(root):
    entries = Counter()
    inventory = root / "scripts" / "sandbox-egress-sites.tsv"
    for lineno, line in enumerate(inventory.read_text().splitlines(), 1):
        if line.startswith("#") or not line.strip():
            continue
        path, anchor, count, scope, boundary, owner = line.split("\t")
        key = (path, anchor)
        if (scope not in {"tenant-business", "deployment", "account", "internal", "separate-service"}
                or not boundary.strip() or not owner.strip() or key in entries or int(count) < 1):
            raise ValueError(f"{inventory}:{lineno}: invalid or duplicate egress classification")
        entries[key] = int(count)
    return entries


def main():
    root = Path(sys.argv[1])
    try:
        actual = discover(root)
        reviewed = approved(root)
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"Sandbox egress inventory could not be checked: {error}", file=sys.stderr)
        return 2
    for label, sites in (("Unclassified outbound site", actual - reviewed),
                         ("Stale outbound classification", reviewed - actual)):
        for (path, anchor), count in sorted(sites.items()):
            print(f"{label} in {path} ({anchor}, count {count})", file=sys.stderr)
    if actual != reviewed:
        return 1
    print(f"Sandbox egress inventory matched {sum(actual.values())} outbound anchors.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
