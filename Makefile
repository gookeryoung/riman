# RimSort 开发入口。
#
# 所有逻辑在 scripts/make.sh（bash，Windows 走 Git Bash，Linux 直跑）；
# 本文件只做目标映射与参数透传，不在 Makefile 里写业务步骤。
#
# 常用：
#   make preflight    开工体检
#   make check-fast   内环静态门禁（秒级）
#   make check        提交前门禁（含测试）
#   make ui           前端类型检查 + 构建

# Windows 上 PATH 里的 bash 可能是 Gow 的 win-bash（静默不执行脚本）或 WSL 存根，
# 都会让 make 目标无声失败。优先显式定位 Git for Windows 的 bash。
ifeq ($(OS),Windows_NT)
  GIT_BASH := $(firstword $(wildcard C:/PROGRA~1/Git/bin/bash.exe) $(wildcard C:/PROGRA~2/Git/bin/bash.exe) $(wildcard C:/Program\ Files/Git/bin/bash.exe) $(wildcard C:/Program\ Files\ \(x86\)/Git/bin/bash.exe))
endif

BASH_BIN ?= $(if $(GIT_BASH),$(GIT_BASH),bash)
V ?=
DRY ?=
# 传给 make.sh：DRY=1 时 make dist 只打印打包计划，不实际构建。
export DRY

# 路径统一加引号：脚本路径不加引号会被 Windows 版 make 把 / 转成 \，
# bash 随后把 scripts/make.sh 当转义序列而找不到文件；bash 路径也可能含空格。
MKTASK = "$(BASH_BIN)" "scripts/make.sh"

.DEFAULT_GOAL := help
.PHONY: help doctor version bump dist scripts-test bench bench-check preflight check check-fast doc-lint constraint-check adr adr-check hooks ui dev b build clean

help:
	@$(MKTASK) help

doctor:
	@$(MKTASK) doctor

version:
	@$(MKTASK) version

bump:
	@$(MKTASK) bump $(V)

dist:
	@$(MKTASK) dist

scripts-test:
	@$(MKTASK) scripts-test

bench:
	@$(MKTASK) bench

bench-check:
	@$(MKTASK) bench-check

preflight:
	@$(MKTASK) preflight

check:
	@$(MKTASK) check

check-fast:
	@$(MKTASK) check-fast

doc-lint:
	@$(MKTASK) doc-lint

constraint-check:
	@$(MKTASK) constraint-check

adr:
	@$(MKTASK) adr

adr-check:
	@$(MKTASK) adr-check

hooks:
	@$(MKTASK) hooks

ui:
	@$(MKTASK) ui

dev:
	@$(MKTASK) dev

b build:
	@$(MKTASK) b

clean:
	@$(MKTASK) clean