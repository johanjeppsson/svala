// Artwork URLs from the API already carry `?v=`; these add a width so the server sends a
// suitably small copy (it rounds up to a standard width).

export function sized(url: string | null | undefined, width: number): string | undefined {
  return url ? `${url}&width=${width}` : undefined;
}

/// `srcset` for an image shown `cssWidth` pixels wide, covering 1x and 2x screens.
export function srcset(url: string | null | undefined, cssWidth: number): string | undefined {
  return url ? `${sized(url, cssWidth)} 1x, ${sized(url, cssWidth * 2)} 2x` : undefined;
}
