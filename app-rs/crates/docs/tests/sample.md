# Orders endpoint: N+1 fix

The orders route loaded each order's items with **its own query**, so 200 orders made *201* round
trips. This report covers the fix, the numbers and what is left. See the [pull request](https://example.com/pr/42).

## What changed

1. Load all items in one query with `orderItems.findMany`.
2. Group them in memory by `orderId`.
3. Keep the response shape as it was:
   - `items` stays an array
   - empty orders get `[]`, never `null`

- [x] Tests pass
- [ ] Deployed

```ts
const items = await db.orderItems.findMany({
  where: { orderId: { in: orders.map((o) => o.id) } },
})
const byOrder = Map.groupBy(items, (i) => i.orderId)
for (const order of orders) order.items = byOrder.get(order.id) ?? []
```

## Numbers

| Orders | Before (ms) | After (ms) | Queries |
|-------:|------------:|-----------:|:-------:|
| 20     | 48          | 9          | 2       |
| 200    | 412         | 14         | 2       |
| 2000   | 4,180       | 61         | 2       |

> Measured on the staging database, warm cache, median of five runs.

![Latency before and after](chart.png)

### Notes

A very long identifier that has to wrap somewhere: `orders_with_items_grouped_by_order_identifier_for_the_response_shape`.

Characters: café, naïve, “quotes”, — dashes, € and ±.

---

Done.
