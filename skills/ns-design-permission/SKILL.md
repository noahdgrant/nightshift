---
name: ns-design-permission
description: How an app's access model is chosen and shaped, from everyone who is signed in, through ownership and levels, to roles as sets of permissions, so that it is no more granular than its people need. Use when a unit adds or changes who may do what.
---

# Permission design

Reference only. Most apps need less than a set of permissions for each role, and each step up is more to build, test and explain.

## Choose the model first

Name the people and programs that use the app, and what each must be able to do and must not. Ask the user when neither the request nor the code tells. Take the first model that serves them all, and say in the spec which one it is and why:

| Model | Fits when |
| --- | --- |
| **Signed in or not** | everyone who gets in may do everything |
| **Ownership** | people do the same things, each to their own |
| **Levels**, such as viewer, member and admin | people differ in how much they may do, and each level includes the one below |
| **Roles as sets of permissions** | two named groups each need something the other must not have |
| **Custom roles** | customers must make roles that nobody can know in advance |

- **A possible future need is no reason** for a later model. Move when somebody you can name is not served.
- **An app that has a model keeps it**, and a new action joins it, unless the unit is about changing it. A unit that changes it says who gains or loses what.
- **A guardrail is not a permission.** When the worry is a mistake and not a person, use an approval or a rule that nobody overrides.
- **A key or another program** gets its access from the same model.

## Ownership and other limits

- **Ownership combines with levels**: a member changes what they own, an admin changes everything. A team owns things only where the app has teams.
- **What somebody owned can be given to another**, so nothing is stranded when they leave.
- **Any other limit on which things** a caller may act on is added only when the unit asks for it. Each one adds a branch to every read, list and count that it narrows.

## Levels

- **Scope a level** to a project or to the whole server, where the app has projects. The usual four are then:

  | Level | Scope | May |
  | --- | --- | --- |
  | Viewer | a project | read |
  | Member | a project | create things, and change what they own |
  | Project admin | a project | everything in it, its people and keys included |
  | System admin | the server | everything, and the server itself |

- **Without projects**, viewer, member and admin are enough. Leave out a level that nobody you named would hold.
- **Use names people know**, the app's own words first.

## From levels on

- **Code checks a permission, never the name of a level or a role.** A permission is one kind of action on one kind of thing, named `thing.verb` (`flags.create`), and each level or role grants a fixed set. Make it no finer than the levels or roles differ: actions on the same thing that the same ones get are one permission, such as `keys.manage`. Changing one's own and changing anyone's are two, when different levels get them. A later model then changes a check only where it splits a permission.
- **A new action joins the permission that fits it, or brings its own**, in the same change, and the spec says which levels or roles get it.
- **People see levels or roles, not permissions.** A refusal tells them what they lack in those words: "needs project admin, or to own this flag".
- **No escalation.** Nobody gives out access that they do not hold themselves, or outside their own scope.

## Roles, only when levels cannot serve

- **A role is a named set of permissions**, and nothing more.
- **A limit is kept apart from the role**: there is no role for each instance.

## Custom roles, only when asked for

- **An edit applies at once** to everyone who holds the role, and is recorded.
- **A role in use cannot be deleted**, and the refusal says what uses it.
- **A caller puts into a role** only permissions it holds itself.

## Proof

Tests through the API show, for the model that was chosen, that each kind of caller can do exactly what it should and is refused the rest, and that a refusal names what was needed. Where access can be given out, they show that escalation is refused.
