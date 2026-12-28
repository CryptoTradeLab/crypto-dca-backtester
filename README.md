# CryptoStratLab

[🇷🇺 Русская версия (README_RU.md)](README_RU.md) · [Download Latest Release](https://github.com/CryptoTradeLab/crypto-dca-backtester/releases/latest) · [YouTube Video](https://youtu.be/dnqibJHUm_c) · [Issues](../../issues) · [Discussions](../../discussions)

**CryptoStratLab** is a free desktop strategy backtester for **Bybit** and **Binance USDT-M** perpetual futures historical data (starting with **DCA** strategies). Built with **Rust + Tauri v2 + Svelte 5**.

> **Status:** `v0.1.0 — Public Beta` (Windows x64 portable build, no installation required).

---

## Screenshots

### Main Backtest View
![Main Backtest View](docs/screenshots/backtest.jpg)

### Parameter Optimizer (`DCA` / `DCA + Filters`)
![Parameter Optimizer](docs/screenshots/optimizer.png)

### Multi-Ticker Scanner (Market Filter)
![Multi-Ticker Market Filter](docs/screenshots/multi_market.png)

---

## Features

- **DCA Strategy Backtesting**
  - Supports **Long** and **Short** directions.
  - Configurable Base Order (BO), Safety Orders (SO), Step %, Step Scale, Volume Scale, Max SO, and Take Profit %.
  - Two modes: **DCA (Original)** and **DCA + Filters** (RSI, SMA, and Pump filters for entry gating).
  - Multi-timeframe execution & charting (`1m`, `5m`, `15m`, `1h`, `4h`, `1D`) aggregated from 1-minute candles.
- **Bybit & Binance USDT-M Data**
  - Downloads historical 1-minute candles directly from public exchange APIs — **no API keys required**.
  - Local Parquet bar database (`%USERPROFILE%\.backtester\data_bybit` and `data_binance`) with built-in download, incremental update, and integrity verification.
  - Includes demo dataset (`HYPEUSDT` 1m, 2026-09-01 to 2026-12-01) so you can run your first backtest immediately.
- **Parameter Optimizer**
  - Multi-threaded grid search over TP, Base Order, SO Step, Step Scale, Volume Scale, and Max SO.
  - Saves optimization history and lets you load any result directly into the main backtest view.
- **Universe (Multi-Ticker) Scanner**
  - Run DCA backtests and parameter sweeps across an entire universe of tickers at once.
  - Filter coins by **trading volume** (Min/Max 30d median volume in USDT) and by **CoinGecko market cap rank** (Top-N).
- **Interactive Analytics**
  - Candlestick chart with entry/SO/TP trade markers and ruler tool.
  - Equity, Drawdown, and Exposure charts plus full trade-by-trade table.

---

## Download and Installation (Windows x64)

1. Open the [Latest Release](https://github.com/CryptoTradeLab/crypto-dca-backtester/releases/latest).
2. Download `Backtester-portable-v0.1.0.zip`.
3. Extract the archive to any folder.
4. Run `backtester-app.exe`.
   - *Note:* Windows SmartScreen may show a warning because the binary is not code-signed. Click **More info** → **Run anyway**.

No installation is required. Settings and local results are stored in the `data` folder next to `backtester-app.exe`.

---

## Backtesting Model & Limitations

To keep results transparent and realistic, note what the simulator models and what it does **not** model:

- **Historical Data:** 1-minute OHLCV candles from Bybit and Binance USDT-M public APIs.
- **Order Execution & Margin:** Simulates Base Order, Safety Orders, average entry price, Take Profit, and liquidation checks on candle data.
- **Fees & Funding:** Accounts for trading fees and funding payments (when funding data is available).
- **Not Modeled:** Slippage, orderbook liquidity/depth, network latency, and exchange matching delays during extreme volatility. Real live trading performance is almost always worse than idealized backtest results.
- **Built-in Strategies Only:** Only the built-in DCA strategies (`DCA` and `DCA + Filters`) are available; custom script/strategy import is not supported in this version.
- **Research Only:** This application is a research and backtesting tool, not a live trading bot — it does not place real orders.

---

## Building from Source

### Prerequisites
- [Rust](https://www.rust-lang.org/tools/install) (stable)
- [Node.js](https://nodejs.org/) (v18+)
- Windows: Microsoft Edge WebView2 (pre-installed on Windows 10/11) and Visual Studio Build Tools (C++).

### Build Steps
```bash
cd frontend
npm install
npx tauri build --no-bundle
```
The compiled binary will be output to `frontend/src-tauri/target/release/backtester-app.exe`.

---

## Feedback and Bug Reports

Found a bug or have a feature idea?
- Report issues in [Issues](../../issues)
- Ask questions or share results in [Discussions](../../discussions)

When reporting a bug, please include:
- Application version (e.g. `v0.1.0`)
- Windows version
- Steps to reproduce, expected vs. actual behavior, and screenshots/logs if available.
- **Never attach API keys, passwords, or private data.**

---

## Disclaimer

This software is provided **"as is"** under the [MIT License](LICENSE) for research and educational purposes only. It is not financial advice. Trading cryptocurrency futures involves a high risk of loss. See [DISCLAIMER.txt](DISCLAIMER.txt) for full details.
