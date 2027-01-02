import type { PublicMonitor } from "./monitors"

export interface Announcement {
  title: string
  content: string
  start: number | null
  end: number | null
}

export interface PageService {
  monitor_id: number
  name: string
  group: string
}

export interface PageConfig {
  slug: string
  title: string
  logo: string
  published: boolean
  services: PageService[]
  announcements: Announcement[]
}

export interface StatusPage extends PageConfig {
  id: number
  revision: number
}

export interface PageSummary extends Pick<StatusPage, "id" | "slug" | "title" | "published" | "revision"> {
  service_count: number
  announcement_count: number
}

export interface PublicStatusData {
  at: number
  title: string
  logo: string
  announcements: Announcement[]
  items: PublicMonitor[]
}

export function statusPath(slug: string) {
  return slug ? "/status/" + slug : "/status"
}
