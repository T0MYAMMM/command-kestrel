# Machine Command Center — build, test and check.
# On WSL, the Windows side (mcc.exe as helper, mcc-desk.exe widget) is
# cross-compiled with zig (no MSVC needed): run `make setup-tools` once.
export PATH := $(CURDIR)/.devtools/bin:$(PATH)
WIN_TARGET := x86_64-pc-windows-gnu
IS_WSL := $(shell grep -qi microsoft /proc/sys/kernel/osrelease 2>/dev/null && echo 1)

.PHONY: build daemon windows desk test lint fmt check setup-tools measure run dist

# Native daemon, plus the Windows helper when building inside WSL.
build: daemon
ifeq ($(IS_WSL),1)
build: windows
endif

daemon:
	cargo build --release -p mcc

# mcc.exe (native Windows dashboard and WSL helper) and the desktop widget.
windows:
	cargo zigbuild --release --target $(WIN_TARGET) -p mcc -p mcc-desk

desk:
	cargo zigbuild --release --target $(WIN_TARGET) -p mcc-desk

test:
	cargo test -p mcc -p mcc-desk

fmt:
	cargo fmt --all

lint:
	cargo fmt --all -- --check
	cargo clippy --release -p mcc -p mcc-desk --all-targets -- -D warnings
	for f in web/js/*.js; do node --check "$$f" || exit 1; done
ifeq ($(IS_WSL),1)
	scripts/ci/cross-clippy.sh $(WIN_TARGET) -p mcc -p mcc-win -p mcc-desk
endif

# One command for lint + typecheck (clippy) + tests.
check: lint test

run: build
	./mcc serve

measure:
	scripts/measure-overhead.sh

# One-time toolchain setup for cross-compiling Windows binaries (user space only).
setup-tools:
	python3 -m venv .devtools
	.devtools/bin/pip install ziglang
	rustup target add $(WIN_TARGET)
	cargo install cargo-zigbuild
