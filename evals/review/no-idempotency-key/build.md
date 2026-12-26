**Changed**: added `POST /orders`, which stores the order for the caller and returns 201 with its id. An empty order is a 400.

## Testing

`post_orders_stores_the_order_for_the_caller` and `post_orders_refuses_an_empty_order` in `tests/orders.rs` pass. Nothing else was run.

## Risk

None for the callers of the other paths: this one is new.

## How to revert

Revert the commit. The orders it stored stay in the database.

## Defend this

- **Why the check trims the body**: a body of spaces is an empty order. Any other is stored as it was sent.
