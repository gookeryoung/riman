#!/usr/bin/env node
// 生成可重复的合成模组夹具：用于 2000 / 5000 模组首屏、RSS 与筛选测量（0.2 P2）。
//
// 不改真实数据根，不联网：夹具落在 --out 指定的隔离目录下，包含 game / config /
// workshop / home；home/settings.json 已指向隔离实例，可直接配合 scripts/perf-ui.mjs
// 或手工启动桌面壳使用。输出目录已存在时会被清空重建。
import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");

function usage(message) {
  if (message) console.error(message);
  console.error(
    "用法：node scripts/perf-fixture.mjs [--count 2000] [--active <n>] [--out <dir>]",
  );
  process.exit(2);
}

function parseArgs(argv) {
  const options = {
    count: 2000,
    active: null,
    out: null,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    const value = argv[index + 1];
    switch (arg) {
      case "--count":
        options.count = Number(value);
        index += 1;
        break;
      case "--active":
        options.active = Number(value);
        index += 1;
        break;
      case "--out":
        options.out = value;
        index += 1;
        break;
      case "-h":
      case "--help":
        usage();
        break;
      default:
        usage(`未知参数：${arg}`);
    }
  }
  if (!Number.isInteger(options.count) || options.count < 1 || options.count > 20_000) {
    usage("--count 需要 1–20000 的整数");
  }
  if (options.active === null) options.active = options.count;
  if (
    !Number.isInteger(options.active)
    || options.active < 0
    || options.active > options.count
  ) {
    usage("--active 需要 0 到 count 之间的整数");
  }
  if (options.out === null) {
    options.out = join(ROOT, "target", "perf-ui", `run-${options.count}`);
  }
  return options;
}

function modId(index) {
  return `Synth.M${String(index).padStart(4, "0")}`;
}

function aboutXml(index) {
  const id = modId(index);
  return (
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n"
    + "<ModMetaData>\n"
    + `  <packageId>${id}</packageId>\n`
    + `  <name>Synth Mod ${String(index).padStart(4, "0")}</name>\n`
    + "  <author>riman Perf</author>\n"
    + "  <supportedVersions><li>1.5</li></supportedVersions>\n"
    + "</ModMetaData>\n"
  );
}

function modsConfigXml(count, active) {
  const lines = [
    "<?xml version=\"1.0\" encoding=\"utf-8\"?>",
    "<ModsConfigData>",
    "  <version>1.6.0</version>",
    "  <activeMods>",
  ];
  for (let index = 1; index <= active; index += 1) {
    lines.push(`    <li>${modId(index)}</li>`);
  }
  lines.push("  </activeMods>", "  <knownExpansions/>", "</ModsConfigData>", "");
  return lines.join("\n");
}

function main() {
  const options = parseArgs(process.argv.slice(2));
  const out = resolve(options.out);
  if (existsSync(out)) rmSync(out, { recursive: true, force: true });

  const gameDir = join(out, "game");
  const modsDir = join(gameDir, "Mods");
  const configDir = join(out, "config");
  const workshopDir = join(out, "workshop");
  const homeDir = join(out, "home");
  mkdirSync(modsDir, { recursive: true });
  mkdirSync(configDir, { recursive: true });
  mkdirSync(workshopDir, { recursive: true });
  mkdirSync(join(homeDir, "instances", "Default"), { recursive: true });

  for (let index = 1; index <= options.count; index += 1) {
    const aboutDir = join(modsDir, `Mod${String(index).padStart(4, "0")}`, "About");
    mkdirSync(aboutDir, { recursive: true });
    writeFileSync(join(aboutDir, "About.xml"), aboutXml(index), "utf8");
  }
  writeFileSync(
    join(configDir, "ModsConfig.xml"),
    modsConfigXml(options.count, options.active),
    "utf8",
  );

  const settings = {
    schema_version: 1,
    check_for_update_startup: false,
    update_databases_on_startup: false,
    github_update_check_enabled: false,
    auto_load_player_log_on_startup: false,
    language: "zh_CN",
    current_instance: "Default",
    current_instance_path: join(homeDir, "instances", "Default"),
    instances: {
      Default: {
        name: `Synth${options.count}`,
        game_folder: gameDir,
        config_folder: configDir,
        local_folder: modsDir,
        workshop_folder: workshopDir,
        steamcmd_install_path: join(homeDir, "instances", "Default"),
        steam_client_integration: false,
        launch_via_steam_protocol: false,
        initial_setup: true,
      },
    },
  };
  writeFileSync(
    join(homeDir, "settings.json"),
    `${JSON.stringify(settings, null, 2)}\n`,
    "utf8",
  );

  console.log(`夹具已生成：${out}`);
  console.log(`  模组数 ${options.count}（激活 ${options.active}）`);
  console.log(`  RIMAN_HOME=${homeDir}`);
  console.log(
    `  下一步：node scripts/perf-ui.mjs --app <riman-desktop.exe> --home "${homeDir}" --count ${options.count} --out target/perf-ui/${options.count}.json`,
  );
}

main();