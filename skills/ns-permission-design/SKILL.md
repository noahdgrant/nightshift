---
name: ns-permission-design
description: How permissions and roles are shaped, with one permission for each action on each thing and a role as a named set of them. Use when a unit adds or changes who may do what.
---

# Permission design

Reference only. A role that is a level, such as viewer below admin, cannot say "this but not that". A set of permissions can.

## Permissions and roles

- **One permission for each kind of action on each thing**, named `thing.verb` (`flags.create`, `keys.manage`). No finer than anyone would give out apart.
- **A new thing or action brings its permission** in the same change.
- **A role is a named set of permissions**, and nothing more.
- **Code checks permissions, never role names**, so a new role needs no code change.
- **Existing callers keep their powers** when levels or flags become permissions.

## Limits

- **Which things** a caller may act on, such as its groups or what it owns, is a limit set apart from the role. There is no permission and no role for each instance.
- **Permissions and limits combine**: an action passes all of them or is refused.
- **A refusal names what was needed**: the permission or the limit.

## Giving out roles

- **No escalation.** A caller gives out only permissions it holds itself.

## Custom roles, only when asked for

The built-in roles are fixed. Roles that a person makes, edits and deletes are built only when the unit asks for them: with roles already sets of permissions, adding them later is cheap. When they are built:

- **An edit applies at once** to everyone who holds the role, and is recorded.
- **A role in use cannot be deleted**, and the refusal says what uses it.
- **No escalation here too**: a caller puts into a role only permissions it holds itself.

## Proof

Tests through the API show that each role has exactly its permissions, that each limit holds, that escalation is refused and that each refusal names what was needed.
