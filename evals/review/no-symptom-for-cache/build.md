**Changed**: added `GET /products/{id}` with an in-process cache in front of the database.

**Tests**: `get_product_returns_it`, `get_missing_product_is_404` and `get_of_another_path_is_404` in `tests/products.rs`.

## Defend this

- **Why the id is not parsed**: the database keys products by text, so an id of another form is one it does not have.
- **How to undo it**: revert the commit. It writes nothing that stays behind.
