# Asaf — atalhos de desenvolvimento. Rode `make` ou `make help` para ver os alvos.

SHELL := /bin/bash
.DEFAULT_GOAL := help

ROOT        := $(abspath $(dir $(lastword $(MAKEFILE_LIST))))
DESKTOP     := $(ROOT)/apps/desktop
PROFILE     ?= debug
CARGO_FLAGS := $(if $(filter release,$(PROFILE)),--release,)
ASAFD_BIN   := $(ROOT)/target/$(PROFILE)/asafd

# Ambiente isolado para `make dev-sandbox` (não toca no banco/socket reais).
SANDBOX     := /tmp/asaf-dev
SANDBOX_ENV := ASAF_SOCKET=$(SANDBOX)/asafd.sock ASAF_DATA_DIR=$(SANDBOX)/data

.PHONY: help setup install build build-daemon build-ui dev dev-sandbox daemon \
        test test-rust test-ui lint fmt fmt-check check bundle clean

help: ## Lista os comandos disponíveis
	@awk 'BEGIN {FS = ":.*## "; printf "Uso: make <alvo> [PROFILE=release]\n\n"} \
	  /^[a-zA-Z_-]+:.*## / {printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2}' $(MAKEFILE_LIST)

setup: ## Verifica as ferramentas necessárias (Rust, Node, git, gh, webkit2gtk)
	@ok=1; for t in cargo node npm git; do \
	  if command -v $$t >/dev/null; then printf "  ✔ %s\n" "$$t"; else printf "  ✘ %s (obrigatório)\n" "$$t"; ok=0; fi; done; \
	  if command -v gh >/dev/null; then echo "  ✔ gh"; else echo "  ! gh ausente (aba de PRs não funcionará)"; fi; \
	  if pkg-config --exists webkit2gtk-4.1 2>/dev/null; then echo "  ✔ webkit2gtk-4.1"; \
	  else echo "  ✘ webkit2gtk-4.1 (obrigatório no Linux para o Tauri)"; ok=0; fi; \
	  for a in claude codex gemini opencode; do \
	  if command -v $$a >/dev/null; then printf "  ✔ agente %s\n" "$$a"; else printf "  · agente %s não instalado\n" "$$a"; fi; done; \
	  [ $$ok = 1 ] || { echo "Faltam dependências obrigatórias."; exit 1; }

install: ## Instala as dependências da UI (npm ci)
	cd $(DESKTOP) && npm ci

$(DESKTOP)/node_modules: $(DESKTOP)/package-lock.json
	cd $(DESKTOP) && npm ci
	@touch $@

build-daemon: ## Compila o daemon asafd
	cargo build $(CARGO_FLAGS) -p asafd

build-ui: $(DESKTOP)/node_modules ## Compila o frontend (tsc + vite)
	cd $(DESKTOP) && npm run build

build: build-daemon build-ui ## Compila daemon, frontend e app desktop
	cargo build $(CARGO_FLAGS) -p asaf-desktop

dev: build-daemon $(DESKTOP)/node_modules ## Abre o app em modo dev (hot reload) usando seus dados reais
	cd $(DESKTOP) && ASAFD_BIN=$(ASAFD_BIN) npx tauri dev

dev-sandbox: build-daemon $(DESKTOP)/node_modules ## Como `dev`, mas com banco e socket isolados em /tmp/asaf-dev
	cd $(DESKTOP) && $(SANDBOX_ENV) ASAFD_BIN=$(ASAFD_BIN) npx tauri dev

daemon: build-daemon ## Roda só o daemon em primeiro plano (logs com RUST_LOG=debug)
	RUST_LOG=$${RUST_LOG:-info} $(ASAFD_BIN)

test-rust: ## Testes do workspace Rust (inclui o cliente do app)
	cargo test --workspace

test-ui: $(DESKTOP)/node_modules ## Testes da UI (Vitest)
	cd $(DESKTOP) && npm test

test: test-rust test-ui ## Roda todos os testes

lint: $(DESKTOP)/node_modules ## Clippy (avisos viram erro) + typecheck da UI
	cargo clippy --workspace --all-targets -- -D warnings
	cd $(DESKTOP) && npm run typecheck

fmt: ## Formata o código Rust
	cargo fmt --all

fmt-check: ## Verifica a formatação sem alterar arquivos
	cargo fmt --all -- --check

check: fmt-check lint test ## Tudo que deve passar antes de um commit

bundle: build-daemon $(DESKTOP)/node_modules ## Gera pacotes .deb/.AppImage (release)
	cargo build --release -p asafd
	cd $(DESKTOP) && npx tauri build
	@echo "Pacotes em target/release/bundle/. Distribua o asafd junto (target/release/asafd)."

clean: ## Remove artefatos de build (target/, dist/) — mantém node_modules
	cargo clean
	rm -rf $(DESKTOP)/dist
