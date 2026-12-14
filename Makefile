.PHONY: setup check quality test format smoke build release-check docs docs-serve

export FLOWFIELD_UPDATE_CHECKS = 0

setup:
	cd factory && cargo fetch --locked
	pnpm --dir web install --frozen-lockfile
	pnpm --dir docs install --frozen-lockfile
	pnpm --dir web exec playwright install chromium

check: quality test docs

quality:
	cd factory && cargo fmt --check
	cd factory && cargo clippy --locked --all-targets -- -D warnings
	pnpm --dir web check

test: build
	cd factory && cargo test --locked --release
	cd factory && for suite in install github_issue dashboard service; do python3 tests/$$suite.py target/release/flowfield || exit 1; done

format:
	cd factory && cargo fmt
	pnpm --dir web format
	pnpm --dir web build:panel

smoke: build
	cd factory && node tests/admin.cjs target/release/flowfield

build:
	cd factory && cargo build --locked --release

release-check: check smoke

docs:
	pnpm --dir docs check

docs-serve:
	pnpm --dir docs dev
