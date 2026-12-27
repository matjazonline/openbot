#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT

mkdir -p "$fixture/src" "$fixture/scripts" "$fixture/empty-path"
cp "$root/scripts/sandbox-egress-boundary-check.sh" "$root/scripts/sandbox-egress-boundary.py" \
    "$root/scripts/rust_source.py" "$fixture/scripts/"
check="$fixture/scripts/sandbox-egress-boundary-check.sh"
inventory="$fixture/scripts/sandbox-egress-sites.tsv"

cat > "$fixture/src/platform.rs" <<'RS'
fn platform() {
    let _ = reqwest :: Client
        ::builder();
}
RS
printf 'src/platform.rs\treqwest::Client::builder\t1\tdeployment\tExplicit deployment configuration\tfixture owner\n' > "$inventory"
"$check"

expect_unclassified() {
    local path=$1 output anchor
    shift
    if output="$("$check" 2>&1)"; then
        echo "Expected the fixture to reject an unclassified outbound site" >&2
        exit 1
    fi
    [[ "$output" == *"Unclassified outbound site in $path"* ]]
    for anchor in "$@"; do
        if [[ "$output" != *"Unclassified outbound site in $path ($anchor, count 1)"* ]]; then
            echo "Expected the fixture to classify $path ($anchor)" >&2
            echo "$output" >&2
            exit 1
        fi
    done
}

printf 'fn extra() { let _ = reqwest::Client::builder(); }\n' >> "$fixture/src/platform.rs"
expect_unclassified src/platform.rs
sed '5d' "$fixture/src/platform.rs" > "$fixture/src/platform.saved"
mv "$fixture/src/platform.saved" "$fixture/src/platform.rs"

cat > "$fixture/src/unknown.rs" <<'RS'
use reqwest::Client as Outbound;
fn new_site() { let _ = Outbound::builder(); }
RS
expect_unclassified src/unknown.rs

cat > "$fixture/src/unknown.rs" <<'RS'
fn new_site() { let _ = reqwest::Client::default(); }
RS
expect_unclassified src/unknown.rs

cat > "$fixture/src/unknown.rs" <<'RS'
#[cfg(test)]
#[allow(dead_code)]
mod tests {
    fn test_helper() {
        let _ = r#"}"#;
        /* braces outside tokens { /* nested } */ */
        let _ = reqwest::Client::new();
    }
}
#[cfg(test)]
fn another_test_helper() { let _ = reqwest::Client::default(); }
RS
"$check"
printf '\nfn after_tests() { let _ = reqwest::Client::new(); }\n' >> "$fixture/src/unknown.rs"
expect_unclassified src/unknown.rs

cat > "$fixture/src/unknown.rs" <<'RS'
fn datagram(payload: &[u8]) -> std::io::Result<()> {
    let socket = std::net::UdpSocket::bind("127.0.0.1:0")?;
    socket.send_to(payload, "127.0.0.1:12345")?;
    std::net::UdpSocket::send(&socket, payload)?;
    Ok(())
}
RS
expect_unclassified src/unknown.rs std::net::UdpSocket::bind .send_to std::net::UdpSocket::send

cat > "$fixture/src/unknown.rs" <<'RS'
async fn datagram(payload: &[u8]) -> std::io::Result<()> {
    use tokio::net::UdpSocket;
    let socket = UdpSocket::bind("127.0.0.1:0").await?;
    socket.send_to(payload, "127.0.0.1:12345").await?;
    socket.try_send_to(payload, "127.0.0.1:12345".parse().unwrap())?;
    Ok(())
}
RS
expect_unclassified src/unknown.rs UdpSocket::bind .send_to .try_send_to
printf 'src/unknown.rs\tUdpSocket::bind\t1\tdeployment\tFixture socket ownership\tfixture owner\nsrc/unknown.rs\t.send_to\t1\tdeployment\tFixture socket ownership\tfixture owner\nsrc/unknown.rs\t.try_send_to\t1\tdeployment\tFixture socket ownership\tfixture owner\n' >> "$inventory"
"$check"
printf '\nfn extra_datagram() { socket.send_to(payload, endpoint); }\n' >> "$fixture/src/unknown.rs"
expect_unclassified src/unknown.rs .send_to
sed '/^src\/unknown.rs[[:space:]]/d' "$inventory" > "$fixture/inventory.saved"
mv "$fixture/inventory.saved" "$inventory"

cat > "$fixture/src/unknown.rs" <<'RS'
async fn clients() {
    reqwest::Client::new().get(url).send().await;
    lettre::AsyncSmtpTransport::<Tokio1Executor>::relay(host)?.build().send(message).await;
    hickory_resolver::Resolver::builder_with_config(config, provider).build().lookup_ip(host).await;
    tokio_tungstenite::connect_async(url).await?.0.send(message).await;
    std::net::TcpStream::connect(address)?;
    tokio::net::TcpSocket::new_v4()?.connect(address).await?;
    socket2::Socket::new(domain, socket2::Type::DGRAM, None)?.send_to_vectored(payload, &address)?;
}
RS
expect_unclassified src/unknown.rs reqwest::Client::new '.send()' \
    'lettre::AsyncSmtpTransport::<Tokio1Executor>::relay' \
    hickory_resolver::Resolver::builder_with_config lookup_ip connect_async \
    std::net::TcpStream::connect tokio::net::TcpSocket::new_v4 socket2::Socket::new .send_to_vectored

if result="$(PATH="$fixture/empty-path" "$BASH" "$check" 2>&1)"; then
    echo "Expected the fixture to require ripgrep" >&2
    exit 1
else
    [[ "$?" == 2 && "$result" == *"ripgrep (rg) is required"* ]]
fi
echo "Sandbox egress boundary self-tests passed."
