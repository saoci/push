export const formats = ["image/png", "image/jpeg", "image/webp", "image/svg+xml"]

export async function readLogo(file: File) {
  if (!formats.includes(file.type)) throw new Error("请选择 PNG、JPG、WebP 或 SVG 图片")
  if (file.size > 5 * 1024 * 1024) throw new Error("Logo 文件不能超过 5 MiB")
  const image = new Image()
  image.src = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result))
    reader.onerror = () => reject(new Error("无法读取图片，请重新选择"))
    reader.readAsDataURL(file)
  })
  try {
    await image.decode()
  } catch {
    throw new Error("无法识别图片，请重新选择")
  }
  // Fit the entire image into the square used for the sidebar and favicon.
  const canvas = document.createElement("canvas")
  const side = 96
  canvas.width = canvas.height = side
  const ctx = canvas.getContext("2d")
  if (!ctx || !image.naturalWidth || !image.naturalHeight) throw new Error("无法处理这张图片")
  const scale = side / Math.max(image.naturalWidth, image.naturalHeight)
  const width = image.naturalWidth * scale
  const height = image.naturalHeight * scale
  ctx.imageSmoothingQuality = "high"
  ctx.drawImage(image, (side - width) / 2, (side - height) / 2, width, height)
  return canvas.toDataURL("image/png")
}
