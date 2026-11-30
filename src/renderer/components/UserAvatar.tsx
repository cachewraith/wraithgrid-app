// The signed-in user's picture, or their first letter (#174). The picture comes as a data URL
// from Rust: the page itself loads nothing from the network.
import { useEffect, useState } from 'react'
import { useCloud } from '../app/cloud'
import { Initial } from './AccountIcon'

export function useUserPhoto(): string | null {
  const account = useCloud()
  const image = account?.status?.user?.image ?? null
  const cloud = account?.cloud
  const [loaded, setLoaded] = useState<{ image: string; data: string } | null>(null)
  useEffect(() => {
    if (!cloud || !image) return
    let live = true
    void cloud.photo().then((data) => live && setLoaded(data ? { image, data } : null))
    return () => {
      live = false
    }
  }, [cloud, image])
  return loaded && loaded.image === image ? loaded.data : null
}

export function UserAvatar({
  name,
  size,
  photo
}: {
  name: string
  size: number
  photo: string | null
}) {
  if (!photo) return <Initial name={name} size={size} />
  return <img className="user-photo" src={photo} alt="" width={size} height={size} />
}
