# niimblue-rs — 开发便利目标
#
#   make run      # 快速调试（cargo run）
#   make app      # macOS: 构建 .app（带 icon）并用 open 启动
#   make icon     # 重新生成 assets/icons/ 下的图标
#   make check    # 质量门：fmt + clippy + test

BIN       := niimblue-rs
APP_NAME  := NIIMBlue
BUNDLE    := target/$(APP_NAME).app
VERSION   := $(shell grep -m1 '^version = ' Cargo.toml | sed 's/[^"]*"\(.*\)"/\1/')
CARGO_ARGS ?=
WIN_TARGET := x86_64-pc-windows-msvc
WIN_LLVM   := $(shell brew --prefix lld@21 2>/dev/null)

.PHONY: help run release app bundle icon win-check win-build check fmt clippy test clean

help: ## 列出所有目标
	@grep -E '^[a-zA-Z_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN{FS=":.*?## "}; {printf "  \033[36m%-10s\033[0m %s\n", $$1, $$2}'

run: ## 调试模式运行（cargo run，可加 CARGO_ARGS）
	cargo run $(CARGO_ARGS)

release: ## release 模式运行
	cargo run --release $(CARGO_ARGS)

app: icon ## 构建 .app 并打开（Dock 显示图标）
	$(MAKE) bundle
	open "$(BUNDLE)"

bundle: icon ## 打包 target/NIIMBlue.app（仅 macOS，不含启动）
	@if [ "$$(uname)" != "Darwin" ]; then \
		echo "app bundle only supported on macOS"; exit 1; \
	fi
	cargo build --release
	@mkdir -p "$(BUNDLE)/Contents/MacOS" "$(BUNDLE)/Contents/Resources"
	cp target/release/$(BIN) "$(BUNDLE)/Contents/MacOS/$(BIN)"
	cp assets/icons/macos/icon.icns "$(BUNDLE)/Contents/Resources/icon.icns"
	@cat > "$(BUNDLE)/Contents/Info.plist" <<-EOF
	<?xml version="1.0" encoding="UTF-8"?>
	<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
	<plist version="1.0">
	<dict>
		<key>CFBundleName</key><string>$(APP_NAME)</string>
		<key>CFBundleDisplayName</key><string>$(APP_NAME)</string>
		<key>CFBundleIdentifier</key><string>com.tbxark.$(BIN)</string>
		<key>CFBundleExecutable</key><string>$(BIN)</string>
		<key>CFBundleIconFile</key><string>icon</string>
		<key>CFBundlePackageType</key><string>APPL</string>
		<key>CFBundleShortVersionString</key><string>$(VERSION)</string>
		<key>CFBundleVersion</key><string>$(VERSION)</string>
		<key>NSHighResolutionCapable</key><true/>
	</dict>
	</plist>
	EOF
	@echo "-> $(BUNDLE) ready"

icon: ## 重新生成 assets/icons/ 下所有图标
	python3 assets/icons/generate.py

win-check: ## Windows 交叉编译 check（macOS: cargo install cargo-xwin + brew install lld@21）
	@PATH="$(WIN_LLVM)/bin:$$PATH" cargo xwin check --target $(WIN_TARGET) --workspace

win-build: ## Windows 交叉编译 release（icon.ico 已嵌入 exe）
	@PATH="$(WIN_LLVM)/bin:$$PATH" cargo xwin build --release --target $(WIN_TARGET) --workspace

check: ## fmt + clippy + test 一条龙
	$(MAKE) fmt clippy test

fmt: ## 格式化
	cargo fmt --all

clippy: ## 静态检查（warnings 视为错误）
	cargo clippy --workspace --all-targets -- -D warnings

test: ## 跑测试
	cargo test --workspace

clean: ## 清理构建产物
	cargo clean
	rm -rf target/$(APP_NAME).app
