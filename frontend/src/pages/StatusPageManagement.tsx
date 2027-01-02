import { Alert } from "../components/Common"
import { PageLoading } from "../components/PageLoading"
import { StatusPages } from "../components/StatusPages"
import { useMonitors } from "../hooks/useMonitors"

export default function StatusPageManagement({ revision, refresh }: { revision: number; refresh: () => void }) {
  const { data, error, loading, feed } = useMonitors(revision)
  if (loading && !data) return <PageLoading section="#monitors/status-pages" label="正在加载状态页" />
  return (
    <>
      <Alert text={error} />
      {data && <StatusPages monitors={data} revision={revision} feed={feed} refresh={refresh} />}
    </>
  )
}
