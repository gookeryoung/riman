import { getApi } from "../client";
import { errorMessage } from "../errors";
import type { ModGroupItem, ModLinkSet } from "../types";
import { toasts } from "./toast.svelte";

/**
 * 分组与联动集缓存（ADR 0031 / ADR 0032）。
 *
 * 真值在 `aux.db`；写操作成功后重拉 `GET /api/groups` 与 `GET /api/mod-links`。
 * 不直接依赖 mods store（由调用方在写成功后刷新模组列表），避免循环依赖。
 */
export class GroupsStore {
  items = $state<ModGroupItem[]>([]);
  /** 联动集：`{ link_id, ids }`，只含当前扫描到的模组。 */
  links = $state<ModLinkSet[]>([]);
  loaded = $state(false);
  private groupIndex: { source: ModGroupItem[]; byId: Map<number, ModGroupItem> } | null = null;
  private linkIndex: { source: ModLinkSet[]; byId: Map<number, ModLinkSet> } | null = null;

  async load(): Promise<void> {
    try {
      const [groups, links] = await Promise.all([getApi().listGroups(), getApi().getModLinks()]);
      this.items = groups.items;
      this.links = links.items;
      this.loaded = true;
    } catch {
      // 分组 / 联动读取失败不阻塞模组列表；下次刷新或修改会再试。
    }
  }

  private groupMap(): Map<number, ModGroupItem> {
    if (!this.groupIndex || this.groupIndex.source !== this.items) {
      const byId = new Map<number, ModGroupItem>();
      for (const group of this.items) byId.set(group.id, group);
      this.groupIndex = { source: this.items, byId };
    }
    return this.groupIndex.byId;
  }

  private linkMap(): Map<number, ModLinkSet> {
    if (!this.linkIndex || this.linkIndex.source !== this.links) {
      const byId = new Map<number, ModLinkSet>();
      for (const link of this.links) byId.set(link.link_id, link);
      this.linkIndex = { source: this.links, byId };
    }
    return this.linkIndex.byId;
  }

  groupById(id: number | null): ModGroupItem | null {
    if (id === null) return null;
    return this.groupMap().get(id) ?? null;
  }

  /** 某个联动集的全部成员 id（含当前被筛选隐藏的成员）。 */
  linkMemberIds(linkId: number | null): string[] {
    if (linkId === null) return [];
    return this.linkMap().get(linkId)?.ids ?? [];
  }

  async create(name: string, color: string | null): Promise<boolean> {
    try {
      await getApi().createGroup({ name, color });
      await this.load();
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  async update(
    id: number,
    patch: { name?: string; color?: string | null },
  ): Promise<boolean> {
    try {
      await getApi().updateGroup(id, patch);
      await this.load();
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  async remove(id: number): Promise<boolean> {
    try {
      await getApi().deleteGroup(id);
      await this.load();
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  async reorder(ids: number[]): Promise<boolean> {
    try {
      const response = await getApi().reorderGroups(ids);
      this.items = response.items;
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  /** 批量设组（`groupId = null` 清除归属）；成功后调用方应刷新模组列表。 */
  async assign(ids: readonly string[], groupId: number | null): Promise<boolean> {
    try {
      await getApi().setModGroup([...ids], groupId);
      await this.load();
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  /** 把所选模组设为同一联动集；成功后调用方应刷新模组列表。 */
  async link(ids: readonly string[]): Promise<boolean> {
    try {
      const response = await getApi().linkMods([...ids]);
      this.links = response.items;
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }

  /** 解除所选模组的联动；成功后调用方应刷新模组列表。 */
  async unlink(ids: readonly string[]): Promise<boolean> {
    try {
      const response = await getApi().unlinkMods([...ids]);
      this.links = response.items;
      return true;
    } catch (error) {
      toasts.push(errorMessage(error), "error");
      return false;
    }
  }
}

export const groups = new GroupsStore();