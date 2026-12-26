/**
 * Explorer "LyX Outline" tree: Table of Contents / Figures / Tables / Equations / …
 *
 * Children are resolved by TreeItem.id (not `element.node`) so VS Code refresh/restore
 * cannot hit `Cannot read properties of undefined (reading 'type')`.
 */

import * as vscode from "vscode";
import type { LiveChanges } from "./previewChanges";
import { fsPathKey } from "./fsPath";
import {
  formatChangeTime,
  type LiveNavEntry,
  type LiveNavigate,
  type LiveOutlineEntry,
} from "./previewSession";
import {
  buildNavigateRoots,
  type NavNode,
  type OutlineEntryLike,
} from "./outlineNest";

function nodeId(node: NavNode): string {
  if (node.type === "group") return `group:${node.key}`;
  if (node.type === "heading") return `h:${node.entry.id}`;
  if (node.type === "change") return `c:${node.entry.anchorId}`;
  return `i:${node.entry.kind}:${node.entry.id}:${node.entry.name ?? ""}`;
}

function childNodes(node: NavNode): NavNode[] {
  if (node.type === "group") return node.children;
  if (node.type === "heading") {
    return node.nested.children.map((n) => ({
      type: "heading" as const,
      entry: n.entry,
      nested: n,
    }));
  }
  if (node.type === "item") {
    return (node.entry.children ?? []).map((e) => ({ type: "item" as const, entry: e }));
  }
  return [];
}

export class NavigateTreeItem extends vscode.TreeItem {
  constructor(node: NavNode) {
    // super() must run before touching `this`; branch on node.type first.
    if (node.type === "group") {
      super(node.label, vscode.TreeItemCollapsibleState.Expanded);
      this.iconPath = new vscode.ThemeIcon(
        node.key === "outline"
          ? "list-tree"
          : node.key === "changes"
          ? "diff"
          : node.key.startsWith("changes/author/")
          ? "person"
          : node.key === "labels"
          ? "tag"
          : node.key === "equations"
          ? "symbol-number"
          : "symbol-misc",
      );
      this.contextValue = "lyxNavGroup";
    } else if (node.type === "heading") {
      super(
        node.nested.name,
        node.nested.children.length > 0
          ? vscode.TreeItemCollapsibleState.Expanded
          : vscode.TreeItemCollapsibleState.None,
      );
      this.description = node.entry.id;
      this.iconPath = new vscode.ThemeIcon("symbol-namespace");
      this.command = {
        command: "lyx-preview.revealOutline",
        title: "Reveal",
        arguments: [node.entry.id, node.entry.line],
      };
    } else if (node.type === "change") {
      const e = node.entry;
      const verb = e.type === "inserted" ? "Inserted" : "Deleted";
      const text = e.paragraph_break ? [e.snippet, "¶"].filter(Boolean).join(" ") : e.snippet;
      super(
        `${e.ordinal} ${verb} — ${text}`,
        vscode.TreeItemCollapsibleState.None,
      );
      const time = formatChangeTime(e.ts);
      this.description = time ? `${e.author} · ${time}` : e.author;
      if (e.paragraph_break) {
        this.accessibilityInformation = {
          label: [`${e.ordinal} ${verb} paragraph break`, e.snippet, this.description].filter(Boolean).join(", "),
        };
      }
      this.iconPath = new vscode.ThemeIcon(
        e.type === "inserted" ? "diff-added" : "diff-removed",
      );
      this.command = {
        command: "lyx-preview.revealOutline",
        title: "Reveal Change",
        arguments: [e.anchorId],
      };
    } else {
      const e = node.entry;
      const label = e.number
        ? (e.text ? `${e.number} ${e.text}` : e.number)
        : (e.name || e.text || e.id);
      const hasKids = (e.children?.length ?? 0) > 0;
      super(
        label,
        hasKids
          ? vscode.TreeItemCollapsibleState.Expanded
          : vscode.TreeItemCollapsibleState.None,
      );
      this.description = e.name ? `${e.name} → #${e.id}` : `#${e.id}`;
      this.iconPath = new vscode.ThemeIcon(
        e.kind === "figure"
          ? "file-media"
          : e.kind === "table"
          ? "table"
          : e.kind === "equation"
          ? "symbol-number"
          : e.kind === "label"
          ? "tag"
          : "symbol-misc",
      );
      this.command = {
        command: "lyx-preview.revealOutline",
        title: "Reveal",
        arguments: [e.id, e.line],
      };
    }
    this.id = nodeId(node);
  }
}

export class LyxOutlineTreeProvider implements vscode.TreeDataProvider<NavigateTreeItem> {
  private readonly _onDidChange = new vscode.EventEmitter<NavigateTreeItem | undefined | null>();
  readonly onDidChangeTreeData = this._onDidChange.event;
  private source?: {
    key?: string; outline: OutlineEntryLike[]; navigate?: LiveNavigate; changes?: LiveChanges;
  };
  private roots?: NavigateTreeItem[];
  private readonly pending = new Map<string, { item: NavigateTreeItem; node: NavNode }>();
  private readonly childrenById = new Map<string, NavigateTreeItem[]>();
  private readonly parents = new Map<string, NavigateTreeItem>();

  refresh(
    filePath: string | undefined,
    outline: OutlineEntryLike[],
    navigate?: LiveNavigate,
    changes?: LiveChanges,
  ): void {
    // Render arrays are immutable. Splits and focus changes can republish the same snapshot.
    const key = filePath && fsPathKey(filePath);
    const previous = this.source;
    if (previous && previous.key === key && previous.outline === outline &&
        previous.navigate === navigate && previous.changes === changes) return;
    this.source = { key, outline, navigate, changes };
    this.roots = undefined;
    this.pending.clear();
    this.childrenById.clear();
    this.parents.clear();
    const has = outline.length > 0 || Boolean(changes?.length) ||
      Boolean(navigate && Object.values(navigate).some(entries => Array.isArray(entries) && entries.length));
    void vscode.commands.executeCommand("setContext", "lyxPreview.hasOutline", has);
    this._onDidChange.fire(undefined);
  }

  private register(node: NavNode, parent?: NavigateTreeItem): NavigateTreeItem {
    const item = new NavigateTreeItem(node);
    if (parent) this.parents.set(item.id!, parent);
    if (item.collapsibleState !== vscode.TreeItemCollapsibleState.None) {
      this.pending.set(item.id!, { item, node });
    }
    return item;
  }

  private groups(): NavigateTreeItem[] {
    if (!this.source) return [];
    const { outline, navigate, changes } = this.source;
    return this.roots ??= buildNavigateRoots(outline, navigate, changes).map(node => this.register(node));
  }

  private expand(id: string): NavigateTreeItem[] {
    const branch = this.pending.get(id);
    if (!branch) return this.childrenById.get(id) ?? [];
    this.pending.delete(id);
    const children = childNodes(branch.node).map(node => this.register(node, branch.item));
    this.childrenById.set(id, children);
    return children;
  }

  private resolve(element: NavigateTreeItem): string {
    const id = element.id ?? "";
    this.groups();
    if (!id || this.parents.has(id) || this.pending.has(id) || this.childrenById.has(id)) return id;
    // VS Code can restore an old row before requesting its new ancestors.
    // Map iteration also visits branches registered while walking to that ID.
    for (const key of this.pending.keys()) {
      this.expand(key);
      if (this.parents.has(id)) break;
    }
    return id;
  }

  clear(): void {
    this.refresh(undefined, [], undefined, undefined);
  }

  getTreeItem(element: NavigateTreeItem): vscode.TreeItem {
    return element;
  }

  getChildren(element?: NavigateTreeItem): NavigateTreeItem[] {
    return element ? this.expand(this.resolve(element)) : this.groups();
  }

  getParent(element: NavigateTreeItem): NavigateTreeItem | undefined {
    return this.parents.get(this.resolve(element));
  }

  rootGroup(key: string): NavigateTreeItem | undefined {
    return this.groups().find(root => root.id === `group:${key}`);
  }
}

export type { LiveNavEntry, LiveNavigate, LiveOutlineEntry };
