#!/bin/bash
# Start-up script of the VM that becomes the workers' disk image (`rlq image`): the C tools, the pinned Rust toolchain
# and the crates of Cargo.lock, so that the workers need no internet. Powers off when done; its last line on the serial
# console is `RLQ-IMAGE OK` or `RLQ-IMAGE FAILED`.
md() { curl -sf -H 'Metadata-Flavor: Google' "http://metadata.google.internal/computeMetadata/v1/instance/attributes/$1"; }
build() {
  set -euxo pipefail
  export DEBIAN_FRONTEND=noninteractive HOME=/root CARGO_HOME=/opt/cargo RUSTUP_HOME=/opt/rustup
  systemctl disable --now unattended-upgrades apt-daily.timer apt-daily-upgrade.timer || true
  apt-get -o DPkg::Lock::Timeout=300 update -q
  apt-get -o DPkg::Lock::Timeout=300 install -qy build-essential pkg-config libasound2-dev git zstd curl
  local v llvm_cov; v=$(md rust); llvm_cov=$(md llvm-cov)
  curl -sSf https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init -o /tmp/rustup-init
  curl -sSf https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init.sha256 | awk '{print $1"  /tmp/rustup-init"}' | sha256sum -c
  chmod +x /tmp/rustup-init
  /tmp/rustup-init -y --no-modify-path --profile minimal --default-toolchain "$v" -c rustfmt -c clippy -c llvm-tools
  export PATH=/opt/cargo/bin:$PATH
  cargo install --locked cargo-llvm-cov --version "$llvm_cov"
  mkdir -p /tmp/src && md manifests | base64 -d | tar -xz -C /tmp/src
  cd /tmp/src && cargo fetch --locked
  rm -rf /tmp/src /tmp/rustup-init /var/lib/apt/lists/*
  sync
}
if (build); then echo "RLQ-IMAGE OK" >/dev/ttyS0; else echo "RLQ-IMAGE FAILED" >/dev/ttyS0; fi
sleep 30  # so that the console can still be read
poweroff
