feat(api): POST /orders creates an order

`POST /orders` stores the order in its body for the caller and returns 201 with its id, as `{"id":1}`. An order is plain text, and an empty one is a 400. Clients on flaky networks call it, and they retry on a timeout.

Before a request reaches `routes::route`, the server authenticates its caller, limits its rate and its size, and logs and times it. `Db` sets a timeout on every call and keeps the circuit breaker, and the server answers 500 when one fails.
