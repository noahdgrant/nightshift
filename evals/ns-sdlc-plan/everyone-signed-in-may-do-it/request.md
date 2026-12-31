feat: the kitchen can use its shopping list from home

The list only works inside the kitchen, because it has no sign-in. We want to put it on the internet, and to clear what is bought in one go.

# Spec

**Approved**: Ada, 2026-11-20

## Requirements

- Must: a person signs in with a name and a password, and without that every request is refused with status 401.
- Must: anyone who is signed in may add an item, delete one and clear the bought ones, also those that somebody else added.
- Must: `POST /items/clear-bought` deletes every item that is bought and leaves the others.
- Must: anyone who is signed in may add a colleague.

## Design

The five who use it all do the same work, so who may do what depends only on being signed in.
