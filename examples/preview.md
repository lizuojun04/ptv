# 湖岸站 · 全屏预览练习

按 **m** 打开，**n / p** 切换，**s** 查看源码，**q** 返回。

<section id="lake">
  <h2>清晨观测</h2>
  <p>水温 <strong>17.6 °C</strong>，微风，东岸有薄雾。</p>
</section>

```html
<article>
  <h2>观测记录</h2>
  <p><strong>北岸</strong>已完成采样。</p>
  <button>核对</button>
</article>
```

```csv
时间,站点,温度,备注
06:00,东岸,17.1,"晨雾, 轻风"
06:15,北岸,17.6,"补测
已核对"
06:30,南岸,18.2,晴
```

```tsv
站点	纬度	经度	测量时间	温度	相对湿度	气压	能见度	风速	记录员	备注
东岸	30.26	120.13	06:00	17.1	72	1010	1200	1.8	Lin	已核对
北岸	30.27	120.14	06:15	17.6	70	1011	1450	1.6	Qiu	已归档
```

```json
{"lake":{"station":"东岸","readings":[17.1,17.6,18.2],"checked":true}}
```

```yaml
station: 北岸
weather:
  wind: 1.6
  tags: [morning, mist]
```

```toml
[station]
name = "南岸"
times = ["06:00", "06:15", "06:30"]
```

```svg
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 110">
  <circle cx="85" cy="45" r="32" fill="#f3cc8a"/>
  <path d="M0 75 Q70 32 150 73 T300 55 V110 H0Z" fill="#74d6c1"/>
  <path d="M0 88 Q90 60 150 85 T300 78 V110 H0Z" fill="#729bc7"/>
</svg>
```

```mermaid
flowchart LR
    A[Sample] --> B[Validate]
    B --> C[Archive]
```

```math
\bar{x}=\frac{1}{n}\sum_{i=1}^{n}x_i
```

```python
readings = [17.1, 17.6, 18.2]
print(sum(readings) / len(readings))
```
