// @Description: 文本大小检查工具 - 限制文本最大 10MB
// @constant MAX_TEXT_SIZE 最大文本大小 10MB
export const MAX_TEXT_SIZE = 10 * 1024 * 1024

// @Description: 检查文本是否超过大小限制
// @param text 待检查文本
// @return {boolean} 是否超过限制
export function isTextOverLimit(text) {
  if (!text) return false
  return text.length > MAX_TEXT_SIZE
}

// @Description: 检查文件是否超过大小限制
// @param file 待检查文件
// @return {boolean} 是否超过限制
export function isFileOverLimit(file) {
  if (!file) return false
  return file.size > MAX_TEXT_SIZE
}

// @Description: 获取文本大小描述
// @param text 待检查文本
// @return {string} 大小描述（如 "1.5MB"）
export function getTextSizeDesc(text) {
  if (!text) return '0B'
  const bytes = new TextEncoder().encode(text).length
  if (bytes < 1024) return bytes + 'B'
  if (bytes < 1024 * 1024) return (bytes / 1024).toFixed(1) + 'KB'
  return (bytes / 1024 / 1024).toFixed(1) + 'MB'
}
