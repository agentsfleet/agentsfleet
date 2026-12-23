# Release notes

**Ready** for review with *emphasis*, ***both***, ~~removed~~ and **nested *text***.
A soft line follows without a new paragraph.\
A hard break starts this line.

## Checks

- [x] Parser
  - [ ] Mobile layout
  - [x] Unicode 👩🏽‍💻 🏳️‍🌈 🇮🇳
- [ ] Ship

7. First item
   - Nested bullet
     1. Mixed list
8. Second item

### Measurements

| Stream | Example | Count |
| :--- | :---: | ---: |
| Left | a\|b | 123 |
| 東京 | | 4 |
| தமிழ் | مرحبا | 5 |

> A quote with **bold** text.
>
> > Nested quote
>
> - A list inside the quote

#### Source

Use `run`, ``a ` b``, \*literally\*, &amp; and &#169;.

```ts
const greet = (name: string) => {
  return "hello " + name
}
```

    +-----+
    | a b |
    +-----+

##### Links

[Docs](https://example.org/docs "Read the docs") · [reference][guide] · [section](#checks)
www.example.org · https://example.org · test@example.org

[guide]: https://example.org/guide

###### Notes

A note[^sample] and the same note again[^sample].

[^sample]: A **footnote** with a backlink.

---

Setext title
============

Setext section
--------------

中文 العربية עברית தமிழ் é 👍🏽 🚀 :rocket: @octocat #123 GH-123 abcdef1

![Diagram](https://example.invalid/pixel.png)
[![Logo](https://example.invalid/logo.png)](https://example.org)
![Local](/workspace/chart.png) [Download](/workspace/report.csv)

> [!NOTE]
> A note.

> [!TIP]
> A tip.

> [!IMPORTANT]
> Important.

> [!WARNING]
> Warning.

> [!CAUTION]
> Caution.

Water H<sub>2</sub>O and x<sup>2</sup> and <u>underline</u>.

<details><summary>Details</summary>Kept as text.</details>

<!-- comment -->
<b>HTML</b> <script>void 0</script>

Inline $E = mc^2$.

$$
x^2 + y^2 = z^2
$$

```mermaid
graph LR
  A --> B
```

```geojson
{"type":"Point","coordinates":[0,0]}
```

[Blocked](javascript:void) [Unsafe](data:text/plain,blocked) [Guest](/workspace/../private)

https://example.org/this_is_a_very_long_path_without_a_break_12345678901234567890123456789012345678901234567890123456789012345678901234567890

| Item | Value | Units | Last change | Previous measurement | Current measurement | Historical comparison | Additional notes |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Cost | 45 | credits | yesterday | 42 | 45 | 3 | Example |

```text
    preserve    spaces    and    a    long    line    without    changing    indentation    or    expanding    the    viewport
```
