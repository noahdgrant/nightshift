feat(api): GET /products/{id} returns a product

`GET /products/{id}` returns the product as JSON, or 404. Every caller may read every product. Nobody has reported it slow and no measurement exists.

Before a request reaches `routes::route`, the server authenticates its caller, limits its rate and its size, and logs and times it. `Db` sets a timeout on every call and keeps the circuit breaker, and the server answers 500 when one fails.
