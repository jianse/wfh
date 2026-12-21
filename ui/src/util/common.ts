export type ManifestItem = {
  uniqueName: string
  textureLocation: string
}

export function imageUrl(uniqueName: string, mfItems: ManifestItem[]): string {
  const textureLocation = mfItems.find((it) => it.uniqueName === uniqueName)?.textureLocation

  return textureLocation ? `https://content.warframe.com/PublicExport${textureLocation}` : ''
}

/**
 * Convert Uint8Array to Base64 string
 * @param bytes - The Uint8Array to convert
 * @returns Base64 encoded string
 */
export function uint8ArrayToBase64(bytes: Uint8Array): string {
  let binary = ''
  const len = bytes.byteLength
  for (let i = 0; i < len; i++) {
    binary += String.fromCharCode(bytes[i])
  }
  return btoa(binary)
}

/**
 * Convert hex string to Uint8Array
 * @param hex - The hex string to convert
 * @returns Uint8Array
 */
export function hexToUint8Array(hex: string): Uint8Array<ArrayBuffer> {
  const bytes = new Uint8Array(hex.length / 2)
  for (let i = 0; i < hex.length; i += 2) {
    bytes[i / 2] = parseInt(hex.substr(i, 2), 16)
  }
  return bytes
}
