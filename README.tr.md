<p align="center">
  <img src="public/icon.svg" width="72" alt="">
</p>

<h1 align="center">Reclaim</h1>

<p align="center">
  Windows disklerinde neyin yer kapladığını gör, neyi sileceğine kendin karar ver.<br>
  <a href="README.md">English</a> · <strong>Türkçe</strong>
</p>

![Bir diskin dosya türüne göre renklendirilmiş haritası](docs/images/map-tr.png)

Reclaim bir diski ya da klasörü tarar ve alanın nereye gittiğini gösterir. Neyin
silinebileceğini önerir, nedenini açıklar ve silersen ne olacağını söyler. Karar her zaman
senindir ve hiçbir şey kalıcı olarak silinmez.

*Ekran görüntülerindeki dosyalar uydurmadır.*

## Özellikler

- **Tarama:** Yönetici izni olmadan bütün bir diski ya da tek bir klasörü tarar.
- **Sonuçlar:** Liste ya da harita olarak gezilir. En büyük dosya ve klasörler ayrıca listelenir.
- **Arama:** Dosya ve klasörleri ada göre arar, boyut, tür ve tarihe göre filtreler.
- **Öneriler:** Üç grupta gösterilir: güvenli, sen karar ver ve dokunma.
- **Silme:** Adımlar nettir: seç, gözden geçir, onayla. Öğeler Geri Dönüşüm Kutusu'na gider.
- **Geçmiş:** Taşınan her şeyi ve yerinin açılıp açılmadığını gösterir.
- **Ayarlar:** Dil (Türkçe ve İngilizce), açık ya da koyu tema, hariç tutulan klasörler ve kar.

Kısayollar: `Ctrl+F` ada göre arar, `F5` aynı yeri yeniden tarar, `Backspace` bir üst
klasöre çıkar.

| Açıklamalı öneriler | Taşımadan önce son kontrol |
|---|---|
| ![Öneriler](docs/images/suggestions-tr.png) | ![Gözden geçirme](docs/images/review-tr.png) |

## Dosyaların nasıl korunuyor

- Hiçbir şey önceden seçili gelmez. Sen tam listeyi onaylamadan hiçbir şey taşınmaz.
- Öğeler yalnızca Geri Dönüşüm Kutusu'na gider. Sığmayan ya da oraya gidemeyen öğe yerinde
  kalır ve Reclaim nedenini söyler.
- Her öğe taşınmadan hemen önce kontrol edilir. Taramadan sonra değiştiyse yerinde kalır.
- Windows dosyaları, kurulu programlar, WSL ve Docker verileri, uygulamaların ve editör
  eklentilerinin `node_modules` klasörleri seçilemez.
- Bir dosya yalnızca uzun süredir açılmadığı için önerilmez.
- Yalnızca bulutta duran dosyalar asla indirilmez.
- Uygulama internete hiç bağlanmaz. Ayarlar ve geçmiş bilgisayarında kalır.

Bir şeyi Geri Dönüşüm Kutusu'na taşımak henüz yer açmaz. Yer, kutuyu Windows'ta boşaltınca
açılır. Bu yüzden Reclaim iki sayıyı ayrı gösterir.

## Kurulum

64 bit Windows 10 ya da 11 gerekir. Reclaim, Windows 10'da geliştirildi ve test edildi.

1. `Reclaim_x.y.z_x64-setup.exe` dosyasını
   [Releases](https://github.com/Batu-Alp/Reclaim/releases) sayfasından indir.
2. Çalıştır. Yalnızca senin kullanıcına kurulur, yönetici izni istemez.

Kurulum dosyası imzalı değil, bu yüzden Windows SmartScreen uyarı gösterebilir. Kaynağa
güveniyorsan **Ek bilgi** ve **Yine de çalıştır**'ı seç ya da dosyayı kendin derle.

Reclaim, çoğu zaman Windows ile birlikte gelen Microsoft Edge WebView2'yi kullanır. Yoksa ya
da çok eskiyse kurulum onu Microsoft'tan indirir.

Kaldırmak için Windows ayarlarındaki uygulamalar listesini kullan. Silme kutusunu
işaretlemezsen ayarların ve geçmişin kalır. Geri Dönüşüm Kutusu'ndaki öğelere dokunulmaz.

## Kendin derle

MSVC derleme araçlarıyla birlikte [Rust](https://rustup.rs) ve [Node.js](https://nodejs.org)
22.12 ya da daha yeni bir LTS sürümü gerekir.

```powershell
npm ci
npm run app             # uygulamayı geliştirme modunda çalıştırır
npm run app:installer   # kurulum dosyasını target/release/bundle/nsis içine derler
```

Kontrolleri çalıştır:

```powershell
npm run build           # Rust komutlarından önce bir kez gerekir
npm test
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
```

Bazı testler kendi oluşturdukları küçük dosyaları gerçek Geri Dönüşüm Kutusu'na taşır,
Windows'un onları geri yükleyebildiğini kontrol eder ve sonra kaldırır.

`npm run dev` yalnızca arayüzü, sahte veriyle tarayıcıda açar.

## Nasıl yapıldı

Çekirdek Rust ile yazıldı, pencere [Tauri 2](https://tauri.app) kullanıyor, arayüz Vue 3 ve
TypeScript. Yapıyı ve ana kararları, örneğin Windows'un silme işlevinin neden
kullanılmadığını [PLAN.md](PLAN.md) (İngilizce) anlatıyor.

## Sınırlar

- Reclaim, Geri Dönüşüm Kutusu kayıtlarını kendisi yazar ve Microsoft bu biçimi belgelemez.
  Geri yükleme yalnızca Windows 10'da denendi.
- `Program Files` dışındaki programlar, Windows'taki kurulum konumundan, `PATH`'ten ya da
  kaldırma programından tanınır. Kurulum gerektirmeyen programlar tanınmayabilir.
- Kullanıcının erişemediği klasörlerin içine bakamaz, onları ayrıca listeler.
- OneDrive ile eşitlenen dosyalar buradan silinemez, çünkü bu onları buluttan da siler.
- Zamanlanmış silme, registry temizliği ve yinelenen dosya arama yoktur.

## Lisans

[MIT](LICENSE)
