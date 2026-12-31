PREFIX ?= $(HOME)/.local
TRIPLE ?= x86_64-unknown-linux-musl
BINARY = target/$(TRIPLE)/release/ptv
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER := rust-lld

.PHONY: release install check smoke remote-smoke
release:
	cargo build --locked --release --target $(TRIPLE)
	readelf -d $(BINARY) > target/$(TRIPLE)/release/ptv.dynamic
	! grep -q NEEDED target/$(TRIPLE)/release/ptv.dynamic
install: release
	install -d $(DESTDIR)$(PREFIX)/bin
	install -m755 $(BINARY) $(DESTDIR)$(PREFIX)/bin/ptv.new
	mv -f $(DESTDIR)$(PREFIX)/bin/ptv.new $(DESTDIR)$(PREFIX)/bin/ptv
check:
	cargo fmt --check
	cargo clippy --locked --all-targets -- -D warnings
	cargo test --locked

smoke: release
	python3 tests/terminal.py $(BINARY)
	python3 tests/picker.py $(BINARY)

remote-smoke: release
	python3 tests/workspace.py $(BINARY)
	python3 tests/peers.py $(BINARY)
