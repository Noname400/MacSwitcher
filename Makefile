CARGO ?= cargo
BUILD := build
APP := $(BUILD)/MacSwitcher.app
INSTALLED_APP ?= /Applications/MacSwitcher.app
CONTENTS := $(APP)/Contents
RUST_TARGET_DIR := $(abspath $(BUILD)/rust)
TARGETS := aarch64-apple-darwin x86_64-apple-darwin
BINARIES := $(foreach target,$(TARGETS),$(RUST_TARGET_DIR)/$(target)/release/MacSwitcher)
BIN := $(BUILD)/MacSwitcher
MACOSX_DEPLOYMENT_TARGET := 13.0
# A stable certificate keeps the Accessibility permission across rebuilds;
# ad hoc ("-") signatures change with every build and macOS forgets the grant.
SIGN_IDENTITY ?= $(or $(shell security find-identity -v -p codesigning 2>/dev/null | \
	awk '/Apple Development|Developer ID Application|MacSwitcher Local/ {print $$2; exit}'),-)
SOURCES := $(wildcard src/*.rs src/app/*.rs) Cargo.toml Cargo.lock Resources/russian.fst Resources/expressions.txt
DATA := Resources/Russian-Words-LICENSE.txt Resources/en.txt Resources/ru.txt Resources/developer.txt \
        Resources/Wordlists-LICENSE.txt Resources/tmux-ru.sh Resources/tools.txt Resources/typos.tsv \
        Resources/MacSwitcher.icns Resources/SwitchKeyTemplate.pdf

.DELETE_ON_ERROR:

.PHONY: all app install versions test test-tmux clean

all: app

app: $(CONTENTS)/_CodeSignature/CodeResources

$(RUST_TARGET_DIR)/%/release/MacSwitcher: $(SOURCES)
	MACOSX_DEPLOYMENT_TARGET=$(MACOSX_DEPLOYMENT_TARGET) CARGO_TARGET_DIR="$(RUST_TARGET_DIR)" \
		$(CARGO) build --bin MacSwitcher --locked --release --target $*

$(BIN): $(BINARIES)
	xcrun lipo -create $^ -output "$@"

$(CONTENTS)/_CodeSignature/CodeResources: $(BIN) Resources/Info.plist $(DATA) Makefile
	mkdir -p "$(CONTENTS)/MacOS" "$(CONTENTS)/Resources"
	cp "$(BIN)" "$(CONTENTS)/MacOS/MacSwitcher"
	cp Resources/Info.plist "$(CONTENTS)/Info.plist"
	version=$$("$(BIN)" --version) && \
		plutil -insert CFBundleShortVersionString -string "$${version#MacSwitcher }" "$(CONTENTS)/Info.plist"
	cp $(DATA) "$(CONTENTS)/Resources/"
	codesign --force --sign "$(SIGN_IDENTITY)" "$(APP)"
	codesign --verify --strict "$(APP)"
	"$(CONTENTS)/MacOS/MacSwitcher" --check-resources

install: app
	-osascript -e 'tell application id "local.macswitcher.app" to quit' 2>/dev/null
	@for i in 1 2 3 4 5 6 7 8 9 10; do pgrep -x MacSwitcher >/dev/null || break; sleep 0.5; done
	rm -rf "$(INSTALLED_APP)"
	ditto "$(APP)" "$(INSTALLED_APP)"
	open "$(INSTALLED_APP)"

versions:
	@set -e; for app in "$(APP)" "$(INSTALLED_APP)"; do \
		if [ -f "$$app/Contents/Info.plist" ]; then \
			version=$$(plutil -extract CFBundleShortVersionString raw -o - "$$app/Contents/Info.plist"); \
			build_number=$$(plutil -extract CFBundleVersion raw -o - "$$app/Contents/Info.plist"); \
			digest=$$(shasum -a 256 "$$app/Contents/MacOS/MacSwitcher"); \
			printf '%s  %s (%s)  SHA-256 %s\n' "$$app" "$$version" "$$build_number" "$${digest%% *}"; \
		else \
			printf '%s  отсутствует\n' "$$app"; \
		fi; \
	done

test:
	CARGO_TARGET_DIR="$(RUST_TARGET_DIR)" $(CARGO) test --locked --lib --tests

test-tmux:
	python3 tests/TmuxTests.py

.PHONY: release test-release
release:
	@python3 -B scripts/release.py $(DATA)

test-release:
	python3 -B tests/ReleaseTests.py

clean:
	rm -rf "$(BUILD)"
