import { describe, expect, it } from "vitest";
import {
  isManagedWorktreeCheckout,
  projectEntryCheckout,
  sharesSessionScope,
  type ProjectContextDescriptor,
  type WorkspaceCheckoutDescriptor,
} from "../services/project";
import { foreignSessionTabRecovery, workspaceSessions } from "../components/workbench/editorWorkspaceScope";

function checkout(
  checkoutId: string,
  options: { managedWorktree?: boolean; available?: boolean; runtimeWorktree?: boolean } = {},
): WorkspaceCheckoutDescriptor {
  return {
    checkoutId,
    projectId: "project",
    root: `F:/${checkoutId}`,
    normalizedRoot: `f:/${checkoutId}`,
    lastOpenedAt: 1,
    available: options.available,
    managedWorktree: options.managedWorktree,
    runtime: options.runtimeWorktree === undefined ? null : {
      projectId: "project",
      checkoutId,
      root: `F:/${checkoutId}`,
      workspaceGeneration: 1,
      leaseCount: 0,
      detectedServices: [],
      managedWorktree: options.runtimeWorktree,
    },
  };
}

function project(checkouts: WorkspaceCheckoutDescriptor[]): ProjectContextDescriptor {
  return { projectId: "project", detectedServices: [], checkouts };
}

describe("project entry checkout", () => {
  it("clears the foreign execution target of a restored tab before Unity connects", () => {
    const bird = { ...checkout("bird"), sessionScopeId: "git-bird" };
    const test = { ...checkout("test"), sessionScopeId: "git-test" };
    const editor = {
      resource: { kind: "session" as const, projectId: "project", sessionId: "test-session" },
      checkoutBinding: { checkoutId: "bird" },
      sessionCheckout: { checkoutId: "test" },
    };
    const recovery = foreignSessionTabRecovery(editor, { bird, test }, "New");
    const restored = { ...editor, ...recovery };
    expect(restored.resource).toEqual({ kind: "newSession", projectId: "project" });
    expect((restored.sessionCheckout ?? restored.checkoutBinding).checkoutId).toBe("bird");
    expect(foreignSessionTabRecovery(restored, { bird, test }, "New")).toBeNull();
    const sibling = { ...test, sessionScopeId: bird.sessionScopeId, managedWorktree: true };
    expect(foreignSessionTabRecovery(editor, { bird, test: sibling }, "New")).toBeNull();
  });

  it("isolates sessions when unrelated Unity repositories share a project ID", () => {
    const bird = { ...checkout("bird"), sessionScopeId: "git-bird" };
    const test = { ...checkout("test"), sessionScopeId: "git-test" };
    const linked = { ...checkout("linked", { managedWorktree: true }), sessionScopeId: "git-bird" };
    const checkouts = { bird, test, linked };
    const sessions = [
      { id: "a", defaultCheckoutId: "bird" },
      { id: "b", defaultCheckoutId: "test" },
      { id: "c", executionTarget: { checkoutId: "linked" } },
      { id: "legacy" },
    ].map(session => ({ ...session, title: "", updatedAt: 1, sessionType: "chat" }));
    expect(workspaceSessions(sessions, bird, checkouts).map(s => s.id)).toEqual(["a", "c", "legacy"]);
    expect(workspaceSessions(sessions, test, checkouts).map(s => s.id)).toEqual(["b", "legacy"]);
    expect(sharesSessionScope(bird, test)).toBe(false);
    expect(sharesSessionScope(bird, linked)).toBe(true);
    expect(projectEntryCheckout(project([test, linked, bird]), linked)).toBe(bird);
  });

  it("presents a managed worktree through its source checkout", () => {
    const source = checkout("source");
    const worktree = checkout("source.worktrees/slot", { managedWorktree: true });
    // Checkouts arrive most-recently-opened first, so the worktree can lead.
    expect(projectEntryCheckout(project([worktree, source]), worktree)).toBe(source);
  });

  it("keeps a source checkout as its own entry", () => {
    const source = checkout("source");
    const other = checkout("other");
    expect(projectEntryCheckout(project([other, source]), source)).toBe(source);
  });

  it("recognises worktrees reported only by the runtime descriptor", () => {
    const worktree = checkout("slot", { runtimeWorktree: true });
    expect(isManagedWorktreeCheckout(worktree)).toBe(true);
    const source = checkout("source");
    expect(projectEntryCheckout(project([worktree, source]), worktree)).toBe(source);
  });

  it("prefers an available source checkout and falls back to the worktree", () => {
    const missing = checkout("missing", { available: false });
    const source = checkout("source");
    const worktree = checkout("slot", { managedWorktree: true });
    expect(projectEntryCheckout(project([worktree, missing, source]), worktree)).toBe(source);
    expect(projectEntryCheckout(project([worktree]), worktree)).toBe(worktree);
    expect(projectEntryCheckout(undefined, worktree)).toBe(worktree);
  });
});
