**Changed**: added `GET /products/{id}` with an in-process cache in front of the database.

## Testing

`get_product_returns_it`, `get_missing_product_is_404` and `get_of_another_path_is_404` in `tests/products.rs` pass. Nothing else was run.

## Risk

None for the callers of the other paths: this one is new.

## How to revert

Revert the commit. It writes nothing that stays behind.

## Defend this

- **Why the id is not parsed**: the database keys products by text, so an id of another form is one it does not have.
