export type Exchange = 'bybit' | 'binance'

let selectedExchange: Exchange = localStorage.getItem('backtester.exchange') === 'binance' ? 'binance' : 'bybit'

export function getExchange(): Exchange {
  return selectedExchange
}

export function setExchange(exchange: Exchange): void {
  selectedExchange = exchange
  localStorage.setItem('backtester.exchange', exchange)
}
