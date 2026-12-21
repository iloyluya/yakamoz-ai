# Sistem programlama kavramları

- Socket accept, TCP byte stream ve protokol tespiti. BufReader paket sınırları yerine mantıksal mesaj sınırlarını korur.
- HTTP Content-Length, LF sonlandırıcılı NDJSON, SSE bağlantı ömrü ve FIN ile yarım kapatma.
- Thread-per-connection, üretici–tüketici, bounded mpsc, backpressure, atomik sayaçlar ve RAII.
- Çıkarım nesnelerinin tek thread sahipliği, model değişiminde drop ve GPU offload.
- Mmap, demand paging, little-endian biçim, checked arithmetic, checksum ve atomik yayımlama.
- File watcher ve debounce, artımlı embedding önbelleği, düzenli vektör taraması.
- Disk senkronizasyonu geçici dosya verisini kapsar. Güç kesintisi sonrası dizin meta verisinin kalıcılığı bu testlerle doğrulanmadı.
