.PHONY: build test dist android verify-android

VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
PACKAGE := termuxrun-$(VERSION)

build:
	cargo build --locked

test:
	cargo test --locked

dist: test
	mkdir -p target/dist
	tar -czf target/dist/$(PACKAGE).tar.gz --transform='s,^,$(PACKAGE)/,' \
		Cargo.toml Cargo.lock README.md README.es.md architecture.md Makefile .gitignore \
		src tests assets scripts LICENSE
	cd target/dist && sha256sum $(PACKAGE).tar.gz > $(PACKAGE).tar.gz.sha256

android:
	cargo ndk -t arm64-v8a -p 24 build --release --locked --target-dir target
	$(MAKE) verify-android

verify-android:
	bash scripts/check-android.sh target/aarch64-linux-android/release/termuxrun
